//! Use cases. One function per module: it asks the configured providers,
//! concurrently and with a time limit, and returns what the screen shows.
//!
//! Nothing here knows about HTTP or HTML, so the same use cases serve the web
//! interface, the JSON API and any future native client.

// TODO(docs): document every public item, then remove this allowance.
#![allow(missing_docs, clippy::missing_errors_doc, clippy::missing_panics_doc)]

use futures::future::join_all;
use paapeos_core::config::{AgentEntry, AppEntry, Network as NetworkConfig};
use paapeos_core::model::{
    Agent, Alert, App, AppSource, Check, ClusterNode, DnsAnswer, DnsName, DnsOutcome, DnsResolver,
    Filesystem, Health, Library, Machine, Model, Module, Playback, Repository, VaultStatus, Volume,
    Workload,
};
use paapeos_core::ports::ProviderResult;
use paapeos_core::presentation::ui::Screen;
use paapeos_core::service::{ServiceInfo, ServiceStatus};
use paapeos_core::Section;
use serde::Serialize;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

pub mod screens;

pub use paapeos_core::ports::Providers;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionKind {
    Alert,
    Check,
    Machine,
    App,
    Agent,
    Dns,
    Provider,
}

impl AttentionKind {
    /// The translation key of what kind of problem this is.
    pub fn text_key(self) -> &'static str {
        match self {
            AttentionKind::Alert => "attention.alert",
            AttentionKind::Check => "attention.check",
            AttentionKind::Machine => "attention.machine",
            AttentionKind::App => "attention.app",
            AttentionKind::Agent => "attention.agent",
            AttentionKind::Dns => "attention.dns",
            AttentionKind::Provider => "attention.provider",
        }
    }
}

/// Something that needs a person, with where to look at it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Attention {
    pub kind: AttentionKind,
    pub severity: Health,
    pub title: String,
    pub detail: String,
    pub module: Module,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckSummary {
    pub healthy: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub health: Health,
    pub attention: Vec<Attention>,
    pub checks: Section<CheckSummary>,
    pub machines: Section<Vec<Machine>>,
    pub apps: Section<Vec<App>>,
}

/// What every configured DNS server answers for every name that matters.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Dns {
    pub resolvers: Vec<DnsResolver>,
    pub names: Vec<DnsName>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Network {
    pub dns: Section<Dns>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Infra {
    pub machines: Section<Vec<Machine>>,
    pub nodes: Section<Vec<ClusterNode>>,
    pub workloads: Section<Vec<Workload>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Storage {
    pub filesystems: Section<Vec<Filesystem>>,
    pub volumes: Section<Vec<Volume>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Monitoring {
    pub alerts: Section<Vec<Alert>>,
    pub checks: Section<Vec<Check>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelSource {
    pub name: String,
    pub models: Section<Vec<Model>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MachineLearning {
    /// Empty when no model source is configured.
    pub sources: Vec<ModelSource>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CodeHost {
    pub name: String,
    pub repositories: Section<Vec<Repository>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Code {
    /// Empty when no code host is configured.
    pub hosts: Vec<CodeHost>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaServer {
    pub name: String,
    pub libraries: Section<Vec<Library>>,
    pub playing: Section<Vec<Playback>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Media {
    /// Empty when no media server is configured.
    pub servers: Vec<MediaServer>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Vault {
    pub status: Section<VaultStatus>,
}

/// Every module at one moment, for a reader that wants the whole picture.
#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub overview: Overview,
    pub infra: Infra,
    pub storage: Storage,
    pub network: Network,
    pub monitoring: Monitoring,
    pub agents: Section<Vec<Agent>>,
    pub media: Media,
    pub code: Code,
    pub vault: Vault,
    pub services: Vec<ServiceStatus>,
}

/// How long the result of probing the apps and agents is reused. Probing sends
/// one request per app, so it must not run once per page view.
const PROBE_TTL: Duration = Duration::from_secs(15);
/// How long the DNS comparison is reused: one question per name per server.
const DNS_TTL: Duration = Duration::from_secs(30);

/// A value that is expensive to produce, reused for a while. The lock is held
/// while loading, so concurrent page views share one load.
struct Cached<T> {
    ttl: Duration,
    slot: Mutex<Option<(Instant, T)>>,
}

impl<T: Clone> Cached<T> {
    fn new(ttl: Duration) -> Cached<T> {
        Cached {
            ttl,
            slot: Mutex::new(None),
        }
    }

    async fn get<F, Fut>(&self, load: F) -> T
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let mut slot = self.slot.lock().await;
        if let Some((loaded_at, value)) = slot.as_ref() {
            if loaded_at.elapsed() < self.ttl {
                return value.clone();
            }
        }
        let value = load().await;
        *slot = Some((Instant::now(), value.clone()));
        value
    }
}

pub struct Service {
    providers: Providers,
    declared_apps: Vec<AppEntry>,
    declared_agents: Vec<AgentEntry>,
    network: NetworkConfig,
    limit: Duration,
    apps_cache: Cached<Section<Vec<App>>>,
    agents_cache: Cached<Section<Vec<Agent>>>,
    dns_cache: Cached<Section<Dns>>,
    services: Vec<ServiceInfo>,
    services_cache: Cached<Vec<ServiceStatus>>,
}

/// Runs one provider call with a time limit and turns the outcome into a section.
async fn section<T, F>(call: Option<F>, limit: Duration) -> Section<T>
where
    F: Future<Output = ProviderResult<T>>,
{
    match call {
        None => Section::NotConfigured,
        Some(future) => match tokio::time::timeout(limit, future).await {
            Ok(Ok(value)) => Section::Ready(value),
            Ok(Err(error)) => Section::Failed(error.to_string()),
            Err(_) => Section::Failed("timed out".to_string()),
        },
    }
}

impl Service {
    pub fn new(providers: Providers, declared_apps: Vec<AppEntry>, limit: Duration) -> Service {
        Service {
            providers,
            declared_apps,
            declared_agents: Vec::new(),
            network: NetworkConfig::default(),
            limit,
            apps_cache: Cached::new(PROBE_TTL),
            agents_cache: Cached::new(PROBE_TTL),
            dns_cache: Cached::new(DNS_TTL),
            services: Vec::new(),
            services_cache: Cached::new(PROBE_TTL),
        }
    }

    pub fn with_services(mut self, services: Vec<ServiceInfo>) -> Service {
        self.services = services;
        self
    }

    pub fn with_agents(mut self, agents: Vec<AgentEntry>) -> Service {
        self.declared_agents = agents;
        self
    }

    pub fn with_network(mut self, network: NetworkConfig) -> Service {
        self.network = network;
        self
    }

    pub async fn overview(&self) -> Overview {
        let p = &self.providers;
        let (machines, alerts, checks, apps, agents, network) = tokio::join!(
            section(p.machines.as_ref().map(|m| m.machines()), self.limit),
            section(p.alerts.as_ref().map(|a| a.alerts()), self.limit),
            section(p.checks.as_ref().map(|c| c.checks()), self.limit),
            self.apps(),
            self.agents(),
            self.network(),
        );
        let mut attention = attention(&machines, &alerts, &checks, &apps);
        attention.extend(agent_attention(&agents));
        attention.extend(dns_attention(&network.dns));
        sort_by_severity(&mut attention);
        let health = attention
            .iter()
            .fold(Health::Up, |worst, item| worst.worst(item.severity));
        let checks = match checks {
            Section::Ready(list) => Section::Ready(CheckSummary {
                healthy: list.iter().filter(|check| check.healthy).count(),
                total: list.len(),
            }),
            Section::NotConfigured => Section::NotConfigured,
            Section::Failed(error) => Section::Failed(error),
        };
        Overview {
            health,
            attention,
            checks,
            machines,
            apps,
        }
    }

    /// The apps and whether each answers, probed at most once every `PROBE_TTL`.
    pub async fn apps(&self) -> Section<Vec<App>> {
        self.apps_cache.get(|| self.probe_apps()).await
    }

    /// The declared agents, each with its workload and whether its URL answers.
    pub async fn agents(&self) -> Section<Vec<Agent>> {
        self.agents_cache.get(|| self.load_agents()).await
    }

    async fn load_agents(&self) -> Section<Vec<Agent>> {
        if self.declared_agents.is_empty() {
            return Section::NotConfigured;
        }
        let wanted = self.declared_agents.iter().any(|a| a.workload.is_some());
        let workloads = if wanted {
            section(
                self.providers.cluster.as_ref().map(|c| c.workloads()),
                self.limit,
            )
            .await
        } else {
            Section::NotConfigured
        };
        let agents = self.declared_agents.iter().map(|entry| {
            let workloads = &workloads;
            async move {
                let workload = entry.workload.as_deref().and_then(|reference| {
                    find_workload(workloads.ready().map(Vec::as_slice), reference)
                });
                let from_workload = entry.workload.as_ref().map(|_| match workloads {
                    Section::Ready(_) => workload.as_ref().map_or(Health::Down, Workload::health),
                    _ => Health::Unknown,
                });
                let from_url = match (&entry.url, &self.providers.prober) {
                    (Some(url), Some(prober)) => Some(
                        tokio::time::timeout(self.limit, prober.probe(url))
                            .await
                            .unwrap_or(Health::Down),
                    ),
                    _ => None,
                };
                let health = match (from_workload, from_url) {
                    (Some(a), Some(b)) => a.worst(b),
                    (Some(only), None) | (None, Some(only)) => only,
                    (None, None) => Health::Unknown,
                };
                Agent {
                    name: entry.name.clone(),
                    role: entry.role.clone(),
                    url: entry.url.clone(),
                    workload_ref: entry.workload.clone(),
                    workload,
                    health,
                }
            }
        });
        Section::Ready(join_all(agents).await)
    }

    pub async fn network(&self) -> Network {
        Network {
            dns: self.dns_cache.get(|| self.compare_dns()).await,
        }
    }

    /// Asks every configured DNS server for every name that matters.
    async fn compare_dns(&self) -> Section<Dns> {
        let Some(client) = &self.providers.dns else {
            return Section::NotConfigured;
        };
        if self.network.resolvers.is_empty() {
            return Section::NotConfigured;
        }
        let mut names: Vec<String> = self.network.names.clone();
        if self.network.check_app_hosts {
            let apps = self.apps().await;
            for app in apps.ready().into_iter().flatten() {
                names.extend(dns_name_of(&app.url));
            }
        }
        for name in &mut names {
            *name = name.trim_end_matches('.').to_ascii_lowercase();
        }
        names.sort_unstable();
        names.dedup();
        let resolvers = &self.network.resolvers;
        let lookups = names.iter().map(|name| async move {
            let answers = join_all(resolvers.iter().map(|resolver| async move {
                DnsAnswer {
                    resolver: resolver.name.clone(),
                    outcome: tokio::time::timeout(
                        self.limit,
                        client.lookup(&resolver.address, name),
                    )
                    .await
                    .unwrap_or_else(|_| DnsOutcome::Failed("timed out".to_string())),
                }
            }))
            .await;
            DnsName {
                name: name.clone(),
                health: name_health(&answers),
                answers,
            }
        });
        let names: Vec<DnsName> = join_all(lookups).await;
        let resolvers = resolvers
            .iter()
            .enumerate()
            .map(|(index, resolver)| DnsResolver {
                name: resolver.name.clone(),
                address: resolver.address.clone(),
                health: resolver_health(names.iter().filter_map(|name| name.answers.get(index))),
            })
            .collect();
        Section::Ready(Dns { resolvers, names })
    }

    /// Declared apps first, then the ones providers discover, each probed once.
    async fn probe_apps(&self) -> Section<Vec<App>> {
        let mut apps: Vec<App> = self
            .declared_apps
            .iter()
            .map(|entry| App {
                name: entry.name.clone(),
                url: entry.url.clone(),
                category: entry.category.clone(),
                source: AppSource::Declared,
                health: Health::Unknown,
            })
            .collect();
        let discovered = section(
            self.providers.cluster.as_ref().map(|c| c.exposed_apps()),
            self.limit,
        )
        .await;
        match discovered {
            Section::Ready(found) => {
                for app in found {
                    if !apps.iter().any(|known| same_address(&known.url, &app.url)) {
                        apps.push(app);
                    }
                }
            }
            Section::Failed(error) if apps.is_empty() => return Section::Failed(error),
            Section::NotConfigured if apps.is_empty() => return Section::NotConfigured,
            _ => {}
        }
        if let Some(prober) = &self.providers.prober {
            let probes = apps.iter().map(|app| async move {
                tokio::time::timeout(self.limit, prober.probe(&app.url))
                    .await
                    .unwrap_or(Health::Down)
            });
            let results = join_all(probes).await;
            for (app, health) in apps.iter_mut().zip(results) {
                app.health = health;
            }
        }
        Section::Ready(apps)
    }

    pub async fn infra(&self) -> Infra {
        let p = &self.providers;
        let (machines, nodes, workloads) = tokio::join!(
            section(p.machines.as_ref().map(|m| m.machines()), self.limit),
            section(p.cluster.as_ref().map(|c| c.nodes()), self.limit),
            section(p.cluster.as_ref().map(|c| c.workloads()), self.limit),
        );
        Infra {
            machines,
            nodes,
            workloads,
        }
    }

    pub async fn storage(&self) -> Storage {
        let p = &self.providers;
        let (filesystems, volumes) = tokio::join!(
            section(p.machines.as_ref().map(|m| m.filesystems()), self.limit),
            section(p.volumes.as_ref().map(|v| v.volumes()), self.limit),
        );
        Storage {
            filesystems,
            volumes,
        }
    }

    pub async fn monitoring(&self) -> Monitoring {
        let p = &self.providers;
        let (alerts, checks) = tokio::join!(
            section(p.alerts.as_ref().map(|a| a.alerts()), self.limit),
            section(p.checks.as_ref().map(|c| c.checks()), self.limit),
        );
        Monitoring { alerts, checks }
    }

    pub async fn machine_learning(&self) -> MachineLearning {
        let sources = join_all(self.providers.models.iter().map(|provider| async move {
            ModelSource {
                name: provider.name(),
                models: section(Some(provider.models()), self.limit).await,
            }
        }))
        .await;
        MachineLearning { sources }
    }

    /// Any module as a screen: generic blocks, in the reader's language.
    pub async fn screen(&self, module: Module, tx: &screens::Texts<'_>) -> Screen {
        match module {
            Module::Overview => screens::overview(tx, &self.overview().await),
            Module::Apps => screens::apps(tx, &self.apps().await),
            Module::Media => screens::media(tx, &self.media().await),
            Module::Code => screens::code(tx, &self.code().await),
            Module::Agents => screens::agents(tx, &self.agents().await),
            Module::Infra => screens::infra(tx, &self.infra().await),
            Module::Storage => screens::storage(tx, &self.storage().await),
            Module::Network => screens::network(tx, &self.network().await),
            Module::Monitoring => screens::monitoring(tx, &self.monitoring().await),
            Module::Ml => screens::machine_learning(tx, &self.machine_learning().await),
            Module::Vault => screens::vault(tx, &self.vault().await),
            Module::Services => screens::services(tx, &self.services().await),
        }
    }

    /// The service map: every registered service and whether it answers.
    pub async fn services(&self) -> Vec<ServiceStatus> {
        self.services_cache.get(|| self.probe_services()).await
    }

    async fn probe_services(&self) -> Vec<ServiceStatus> {
        let probes = self.services.iter().map(|service| async move {
            let health = match (&service.health_url, &self.providers.prober) {
                (Some(url), Some(prober)) => tokio::time::timeout(self.limit, prober.probe(url))
                    .await
                    .unwrap_or(Health::Down),
                _ => Health::Unknown,
            };
            ServiceStatus {
                service: service.clone(),
                health,
            }
        });
        join_all(probes).await
    }

    pub async fn snapshot(&self) -> Snapshot {
        let (overview, infra, storage, network, monitoring, agents, media, code, vault, services) = tokio::join!(
            self.overview(),
            self.infra(),
            self.storage(),
            self.network(),
            self.monitoring(),
            self.agents(),
            self.media(),
            self.code(),
            self.vault(),
            self.services(),
        );
        Snapshot {
            overview,
            infra,
            storage,
            network,
            monitoring,
            agents,
            media,
            code,
            vault,
            services,
        }
    }

    pub async fn code(&self) -> Code {
        let hosts = join_all(self.providers.code.iter().map(|provider| async move {
            CodeHost {
                name: provider.name(),
                repositories: section(Some(provider.repositories()), self.limit).await,
            }
        }))
        .await;
        Code { hosts }
    }

    pub async fn media(&self) -> Media {
        // Counting the items of every library takes several requests.
        let limit = self.limit * 2;
        let servers = join_all(self.providers.media.iter().map(|provider| async move {
            let (libraries, playing) = tokio::join!(
                section(Some(provider.libraries()), limit),
                section(Some(provider.playing()), limit),
            );
            MediaServer {
                name: provider.name(),
                libraries,
                playing,
            }
        }))
        .await;
        Media { servers }
    }

    pub async fn vault(&self) -> Vault {
        Vault {
            status: section(
                self.providers.vault.as_ref().map(|v| v.status()),
                self.limit,
            )
            .await,
        }
    }
}

fn find_workload(workloads: Option<&[Workload]>, reference: &str) -> Option<Workload> {
    let (namespace, name) = reference.split_once('/')?;
    workloads?
        .iter()
        .find(|workload| workload.namespace == namespace && workload.name == name)
        .cloned()
}

/// The host of `url` when it is a name a DNS server can be asked about.
fn dns_name_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    if authority.starts_with('[') {
        return None; // an IPv6 address
    }
    let host = authority.split(':').next().unwrap_or(authority);
    if host.is_empty() || !host.contains('.') || host.parse::<IpAddr>().is_ok() {
        return None;
    }
    Some(host.to_string())
}

/// A name is fine when every server knows it. Servers that disagree matter
/// only for private addresses: public names often rotate between addresses.
fn name_health(answers: &[DnsAnswer]) -> Health {
    let mut sets: Vec<&Vec<String>> = Vec::new();
    for answer in answers {
        match &answer.outcome {
            DnsOutcome::Addresses(addresses) => sets.push(addresses),
            DnsOutcome::NotFound | DnsOutcome::Failed(_) => return Health::Down,
        }
    }
    let Some(first) = sets.first() else {
        return Health::Unknown;
    };
    let disagree = sets.iter().any(|set| set != first);
    let private = sets.iter().any(|set| {
        set.iter()
            .any(|address| address.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_private()))
    });
    if disagree && private {
        Health::Degraded
    } else {
        Health::Up
    }
}

/// A server is down when it gave no usable answer for any name.
fn resolver_health<'a>(answers: impl Iterator<Item = &'a DnsAnswer>) -> Health {
    let mut asked = false;
    for answer in answers {
        asked = true;
        if !matches!(answer.outcome, DnsOutcome::Failed(_)) {
            return Health::Up;
        }
    }
    if asked {
        Health::Down
    } else {
        Health::Unknown
    }
}

fn agent_attention(agents: &Section<Vec<Agent>>) -> Vec<Attention> {
    let mut items = Vec::new();
    if let Some(error) = agents.error() {
        items.push(Attention {
            kind: AttentionKind::Provider,
            severity: Health::Degraded,
            title: "agents".to_string(),
            detail: error.to_string(),
            module: Module::Agents,
        });
    }
    for agent in agents.ready().into_iter().flatten() {
        if matches!(agent.health, Health::Down | Health::Degraded) {
            items.push(Attention {
                kind: AttentionKind::Agent,
                severity: agent.health,
                title: agent.name.clone(),
                detail: agent.workload_ref.clone().unwrap_or_default(),
                module: Module::Agents,
            });
        }
    }
    items
}

fn dns_attention(dns: &Section<Dns>) -> Vec<Attention> {
    let mut items = Vec::new();
    let Some(dns) = dns.ready() else {
        return items;
    };
    for resolver in dns.resolvers.iter().filter(|r| r.health == Health::Down) {
        items.push(Attention {
            kind: AttentionKind::Dns,
            severity: Health::Down,
            title: resolver.name.clone(),
            detail: resolver.address.clone(),
            module: Module::Network,
        });
    }
    for name in &dns.names {
        if !matches!(name.health, Health::Down | Health::Degraded) {
            continue;
        }
        // A server that is down is reported once, not once per name.
        let missing: Vec<&str> = name
            .answers
            .iter()
            .filter(|answer| !matches!(answer.outcome, DnsOutcome::Addresses(_)))
            .filter(|answer| {
                dns.resolvers
                    .iter()
                    .any(|r| r.name == answer.resolver && r.health != Health::Down)
            })
            .map(|answer| answer.resolver.as_str())
            .collect();
        if name.health == Health::Down && missing.is_empty() {
            continue;
        }
        items.push(Attention {
            kind: AttentionKind::Dns,
            severity: Health::Degraded,
            title: name.name.clone(),
            detail: missing.join(", "),
            module: Module::Network,
        });
    }
    items
}

fn sort_by_severity(items: &mut [Attention]) {
    items.sort_by_key(|item| match item.severity {
        Health::Down => 0,
        Health::Degraded => 1,
        Health::Unknown => 2,
        Health::Up => 3,
    });
}

fn same_address(a: &str, b: &str) -> bool {
    fn host(url: &str) -> &str {
        let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
        rest.split(['/', '?', '#']).next().unwrap_or(rest)
    }
    host(a).eq_ignore_ascii_case(host(b))
}

/// Everything that is wrong right now, most severe first.
fn attention(
    machines: &Section<Vec<Machine>>,
    alerts: &Section<Vec<Alert>>,
    checks: &Section<Vec<Check>>,
    apps: &Section<Vec<App>>,
) -> Vec<Attention> {
    let mut items = Vec::new();
    let mut provider_failed = |name: &str, error: Option<&str>, module: Module| {
        if let Some(error) = error {
            items.push(Attention {
                kind: AttentionKind::Provider,
                severity: Health::Degraded,
                title: name.to_string(),
                detail: error.to_string(),
                module,
            });
        }
    };
    provider_failed("machines", machines.error(), Module::Infra);
    provider_failed("alerts", alerts.error(), Module::Monitoring);
    provider_failed("checks", checks.error(), Module::Monitoring);
    provider_failed("apps", apps.error(), Module::Apps);

    for alert in alerts.ready().into_iter().flatten() {
        items.push(Attention {
            kind: AttentionKind::Alert,
            severity: match alert.severity.as_str() {
                "critical" | "error" => Health::Down,
                _ => Health::Degraded,
            },
            title: alert.name.clone(),
            detail: alert.summary.clone(),
            module: Module::Monitoring,
        });
    }
    for machine in machines.ready().into_iter().flatten().filter(|m| !m.up) {
        items.push(Attention {
            kind: AttentionKind::Machine,
            severity: Health::Down,
            title: machine.name.clone(),
            detail: machine.instance.clone(),
            module: Module::Infra,
        });
    }
    for check in checks.ready().into_iter().flatten().filter(|c| !c.healthy) {
        items.push(Attention {
            kind: AttentionKind::Check,
            severity: Health::Down,
            title: check.name.clone(),
            detail: check.group.clone(),
            module: Module::Monitoring,
        });
    }
    for app in apps
        .ready()
        .into_iter()
        .flatten()
        .filter(|app| app.health == Health::Down)
    {
        items.push(Attention {
            kind: AttentionKind::App,
            severity: Health::Degraded,
            title: app.name.clone(),
            detail: app.url.clone(),
            module: Module::Apps,
        });
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use paapeos_core::ports::{
        AppProber, CheckProvider, ClusterProvider, DnsClient, MachineProvider, ProviderError,
        VaultProvider,
    };
    use std::sync::Arc;

    struct FixedMachines(ProviderResult<Vec<Machine>>);

    #[async_trait]
    impl MachineProvider for FixedMachines {
        async fn machines(&self) -> ProviderResult<Vec<Machine>> {
            self.0.clone()
        }
        async fn filesystems(&self) -> ProviderResult<Vec<Filesystem>> {
            Ok(Vec::new())
        }
    }

    struct FixedChecks(Vec<Check>);

    #[async_trait]
    impl CheckProvider for FixedChecks {
        async fn checks(&self) -> ProviderResult<Vec<Check>> {
            Ok(self.0.clone())
        }
    }

    struct Slow;

    #[async_trait]
    impl VaultProvider for Slow {
        async fn status(&self) -> ProviderResult<VaultStatus> {
            tokio::time::sleep(Duration::from_secs(60)).await;
            unreachable!("the time limit fires first")
        }
    }

    struct DownProber;

    #[async_trait]
    impl AppProber for DownProber {
        async fn probe(&self, _url: &str) -> Health {
            Health::Down
        }
    }

    fn machine(name: &str, up: bool) -> Machine {
        Machine {
            name: name.to_string(),
            instance: format!("{name}:9100"),
            up,
            cpu_percent: None,
            memory_percent: None,
            memory_total_bytes: None,
            root_avail_bytes: None,
            root_size_bytes: None,
        }
    }

    fn check(name: &str, healthy: bool) -> Check {
        Check {
            group: "g".to_string(),
            name: name.to_string(),
            healthy,
            response_ms: None,
            checked_at: None,
        }
    }

    fn service(providers: Providers) -> Service {
        Service::new(providers, Vec::new(), Duration::from_millis(50))
    }

    #[tokio::test]
    async fn nothing_configured_is_reported_as_such_and_is_healthy() {
        let overview = service(Providers::default()).overview().await;
        assert_eq!(overview.health, Health::Up);
        assert!(overview.attention.is_empty());
        assert_eq!(overview.machines, Section::NotConfigured);
        assert_eq!(overview.checks, Section::NotConfigured);
        assert_eq!(overview.apps, Section::NotConfigured);
    }

    #[tokio::test]
    async fn a_machine_down_and_a_failing_check_need_attention() {
        let providers = Providers {
            machines: Some(Arc::new(FixedMachines(Ok(vec![
                machine("a", true),
                machine("b", false),
            ])))),
            checks: Some(Arc::new(FixedChecks(vec![
                check("ok", true),
                check("bad", false),
            ]))),
            ..Providers::default()
        };
        let overview = service(providers).overview().await;
        assert_eq!(overview.health, Health::Down);
        let titles: Vec<&str> = overview
            .attention
            .iter()
            .map(|a| a.title.as_str())
            .collect();
        assert_eq!(titles, vec!["b", "bad"]);
        assert_eq!(
            overview.checks,
            Section::Ready(CheckSummary {
                healthy: 1,
                total: 2
            })
        );
    }

    #[tokio::test]
    async fn a_provider_error_is_shown_instead_of_data() {
        let providers = Providers {
            machines: Some(Arc::new(FixedMachines(Err(ProviderError::Unreachable(
                "prometheus: connection failed".to_string(),
            ))))),
            ..Providers::default()
        };
        let overview = service(providers).overview().await;
        assert_eq!(overview.health, Health::Degraded);
        assert_eq!(
            overview.machines.error(),
            Some("prometheus: connection failed")
        );
        assert_eq!(overview.attention[0].kind, AttentionKind::Provider);
    }

    #[tokio::test]
    async fn a_slow_provider_times_out() {
        let providers = Providers {
            vault: Some(Arc::new(Slow)),
            ..Providers::default()
        };
        let vault = service(providers).vault().await;
        assert_eq!(vault.status.error(), Some("timed out"));
    }

    #[tokio::test]
    async fn declared_apps_are_probed() {
        let providers = Providers {
            prober: Some(Arc::new(DownProber)),
            ..Providers::default()
        };
        let declared = vec![AppEntry {
            name: "Wiki".to_string(),
            url: "http://wiki.example.test".to_string(),
            category: "docs".to_string(),
        }];
        let service = Service::new(providers, declared, Duration::from_millis(50));
        let apps = service.apps().await;
        let apps = apps.ready().expect("declared apps are listed");
        assert_eq!(apps[0].health, Health::Down);
        assert_eq!(apps[0].source, AppSource::Declared);
    }

    #[tokio::test]
    async fn apps_are_not_probed_again_within_the_cache_time() {
        struct CountingProber(std::sync::atomic::AtomicUsize);

        #[async_trait]
        impl AppProber for CountingProber {
            async fn probe(&self, _url: &str) -> Health {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Health::Up
            }
        }

        let prober = Arc::new(CountingProber(std::sync::atomic::AtomicUsize::new(0)));
        let providers = Providers {
            prober: Some(prober.clone()),
            ..Providers::default()
        };
        let declared = vec![AppEntry {
            name: "Wiki".to_string(),
            url: "http://wiki.example.test".to_string(),
            category: "docs".to_string(),
        }];
        let service = Service::new(providers, declared, Duration::from_millis(50));
        service.apps().await;
        service.overview().await;
        service.apps().await;
        assert_eq!(prober.0.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    struct FixedCluster(Vec<Workload>);

    #[async_trait]
    impl ClusterProvider for FixedCluster {
        async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>> {
            Ok(Vec::new())
        }
        async fn workloads(&self) -> ProviderResult<Vec<Workload>> {
            Ok(self.0.clone())
        }
        async fn exposed_apps(&self) -> ProviderResult<Vec<App>> {
            Ok(Vec::new())
        }
    }

    fn agent_entry(name: &str, workload: &str) -> AgentEntry {
        AgentEntry {
            name: name.to_string(),
            role: String::new(),
            url: None,
            workload: Some(workload.to_string()),
        }
    }

    #[tokio::test]
    async fn an_agent_follows_its_workload_and_a_missing_one_is_down() {
        let providers = Providers {
            cluster: Some(Arc::new(FixedCluster(vec![Workload {
                namespace: "ai".to_string(),
                name: "assistant".to_string(),
                kind: "StatefulSet".to_string(),
                ready: 1,
                desired: 1,
            }]))),
            ..Providers::default()
        };
        let service = service(providers).with_agents(vec![
            agent_entry("Assistant", "ai/assistant"),
            agent_entry("Gone", "ai/gone"),
        ]);
        let agents = service.agents().await;
        let agents = agents.ready().expect("declared agents are listed");
        assert_eq!(agents[0].health, Health::Up);
        assert_eq!(agents[0].workload.as_ref().map(|w| w.ready), Some(1));
        assert_eq!(agents[1].health, Health::Down);
        assert!(agents[1].workload.is_none());

        let overview = service.overview().await;
        assert_eq!(overview.health, Health::Down);
        assert_eq!(overview.attention[0].kind, AttentionKind::Agent);
        assert_eq!(overview.attention[0].title, "Gone");
    }

    #[tokio::test]
    async fn an_agent_without_a_cluster_is_unknown_not_down() {
        let service = service(Providers::default())
            .with_agents(vec![agent_entry("Assistant", "ai/assistant")]);
        let agents = service.agents().await;
        assert_eq!(agents.ready().unwrap()[0].health, Health::Unknown);
        assert!(service.overview().await.attention.is_empty());
    }

    /// Answers from a table of (server, name) to address; anything else is not found.
    struct FixedDns(Vec<(&'static str, &'static str, &'static str)>);

    #[async_trait]
    impl DnsClient for FixedDns {
        async fn lookup(&self, server: &str, name: &str) -> DnsOutcome {
            if server == "192.0.2.99" {
                return DnsOutcome::Failed("timed out".to_string());
            }
            self.0
                .iter()
                .find(|(s, n, _)| *s == server && *n == name)
                .map_or(DnsOutcome::NotFound, |(_, _, address)| {
                    DnsOutcome::Addresses(vec![address.to_string()])
                })
        }
    }

    fn network(names: &[&str], resolvers: &[(&str, &str)]) -> NetworkConfig {
        NetworkConfig {
            resolvers: resolvers
                .iter()
                .map(|(name, address)| paapeos_core::config::ResolverEntry {
                    name: name.to_string(),
                    address: address.to_string(),
                })
                .collect(),
            names: names.iter().map(|name| name.to_string()).collect(),
            check_app_hosts: true,
        }
    }

    #[tokio::test]
    async fn a_name_only_one_dns_server_knows_needs_attention() {
        let providers = Providers {
            dns: Some(Arc::new(FixedDns(vec![
                ("192.0.2.1", "git.home.test", "10.0.0.5"),
                ("192.0.2.2", "git.home.test", "10.0.0.5"),
                ("192.0.2.1", "wiki.home.test", "10.0.0.6"),
            ]))),
            ..Providers::default()
        };
        let declared = vec![AppEntry {
            name: "Wiki".to_string(),
            url: "http://Wiki.home.test:8080/start".to_string(),
            category: "docs".to_string(),
        }];
        let service =
            Service::new(providers, declared, Duration::from_millis(50)).with_network(network(
                &["git.home.test"],
                &[("Main", "192.0.2.1"), ("Backup", "192.0.2.2")],
            ));
        let network = service.network().await;
        let dns = network.dns.ready().expect("dns is configured");
        let names: Vec<(&str, Health)> = dns
            .names
            .iter()
            .map(|name| (name.name.as_str(), name.health))
            .collect();
        assert_eq!(
            names,
            vec![
                ("git.home.test", Health::Up),
                ("wiki.home.test", Health::Down)
            ]
        );
        assert!(dns.resolvers.iter().all(|r| r.health == Health::Up));

        let overview = service.overview().await;
        let item = overview
            .attention
            .iter()
            .find(|item| item.kind == AttentionKind::Dns)
            .expect("the missing name is reported");
        assert_eq!(item.title, "wiki.home.test");
        assert_eq!(item.detail, "Backup");
    }

    #[tokio::test]
    async fn a_dns_server_that_is_down_is_reported_once() {
        let providers = Providers {
            dns: Some(Arc::new(FixedDns(vec![
                ("192.0.2.1", "a.home.test", "10.0.0.5"),
                ("192.0.2.1", "b.home.test", "10.0.0.6"),
            ]))),
            ..Providers::default()
        };
        let service = service(providers).with_network(network(
            &["a.home.test", "b.home.test"],
            &[("Main", "192.0.2.1"), ("Backup", "192.0.2.99")],
        ));
        let overview = service.overview().await;
        let titles: Vec<&str> = overview
            .attention
            .iter()
            .map(|item| item.title.as_str())
            .collect();
        assert_eq!(titles, vec!["Backup"]);
    }

    #[test]
    fn servers_that_disagree_matter_only_for_private_addresses() {
        let answers = |a: &str, b: &str| {
            vec![
                DnsAnswer {
                    resolver: "Main".to_string(),
                    outcome: DnsOutcome::Addresses(vec![a.to_string()]),
                },
                DnsAnswer {
                    resolver: "Backup".to_string(),
                    outcome: DnsOutcome::Addresses(vec![b.to_string()]),
                },
            ]
        };
        assert_eq!(name_health(&answers("10.0.0.1", "10.0.0.1")), Health::Up);
        assert_eq!(
            name_health(&answers("10.0.0.1", "10.0.0.2")),
            Health::Degraded
        );
        assert_eq!(
            name_health(&answers("203.0.113.1", "203.0.113.2")),
            Health::Up
        );
    }

    #[test]
    fn only_names_are_asked_to_dns_servers() {
        assert_eq!(
            dns_name_of("https://git.home.test:3000/x"),
            Some("git.home.test".to_string())
        );
        assert_eq!(dns_name_of("http://192.0.2.7:8080/"), None);
        assert_eq!(dns_name_of("http://[2001:db8::1]/"), None);
        assert_eq!(dns_name_of("http://localhost:8080/"), None);
    }

    #[test]
    fn addresses_are_compared_by_host() {
        assert!(same_address("http://a.test/", "https://A.test/path"));
        assert!(!same_address("http://a.test", "http://b.test"));
    }

    #[tokio::test]
    async fn every_screen_survives_a_json_round_trip() {
        let mut busy = machine("node-1", true);
        busy.cpu_percent = Some(42.0);
        busy.root_size_bytes = Some(100 * 1024 * 1024 * 1024);
        busy.root_avail_bytes = Some(40 * 1024 * 1024 * 1024);
        let providers = Providers {
            machines: Some(Arc::new(FixedMachines(Ok(vec![
                busy,
                machine("node-2", false),
            ])))),
            checks: Some(Arc::new(FixedChecks(vec![
                check("web", true),
                check("db", false),
            ]))),
            vault: Some(Arc::new(RefusingVault)),
            ..Providers::default()
        };
        let apps = vec![AppEntry {
            name: "Wiki".to_string(),
            url: "https://wiki.example.com".to_string(),
            category: "docs".to_string(),
        }];
        let service = Service::new(providers, apps, Duration::from_millis(200));
        let i18n = paapeos_core::presentation::i18n::I18n::load().unwrap();
        let tx = screens::Texts {
            i18n: &i18n,
            lang: paapeos_core::presentation::i18n::Lang::En,
            site: "Lab",
            adapters: &[],
        };
        for module in Module::ALL {
            let screen = service.screen(module, &tx).await;
            let json = serde_json::to_string(&screen).expect("serializes");
            let back: Screen = serde_json::from_str(&json).expect("deserializes");
            assert_eq!(back, screen, "{}", module.slug());
        }
    }

    struct RefusingVault;

    #[async_trait]
    impl VaultProvider for RefusingVault {
        async fn status(&self) -> ProviderResult<VaultStatus> {
            Err(ProviderError::Unauthorized("vault: HTTP 401".to_string()))
        }
    }
}
