//! Use cases. One function per module: it asks the configured providers,
//! concurrently and with a time limit, and returns what the screen shows.
//!
//! Nothing here knows about HTTP or HTML, so the same use cases serve the web
//! interface, the JSON API and any future native client.

use futures::future::join_all;
use paapeos_core::config::AppEntry;
use paapeos_core::model::{
    Alert, App, AppSource, Check, ClusterNode, Filesystem, Health, Machine, Model, Module,
    VaultStatus, Volume, Workload,
};
use paapeos_core::ports::{
    AlertProvider, AppProber, CheckProvider, ClusterProvider, MachineProvider, ModelProvider,
    ProviderResult, VaultProvider, VolumeProvider,
};
use paapeos_core::Section;
use serde::Serialize;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// The providers that are configured. `None` means "not configured".
#[derive(Clone, Default)]
pub struct Providers {
    pub machines: Option<Arc<dyn MachineProvider>>,
    pub alerts: Option<Arc<dyn AlertProvider>>,
    pub checks: Option<Arc<dyn CheckProvider>>,
    pub cluster: Option<Arc<dyn ClusterProvider>>,
    pub volumes: Option<Arc<dyn VolumeProvider>>,
    pub models: Vec<Arc<dyn ModelProvider>>,
    pub vault: Option<Arc<dyn VaultProvider>>,
    pub prober: Option<Arc<dyn AppProber>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionKind {
    Alert,
    Check,
    Machine,
    App,
    Provider,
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
pub struct Vault {
    pub status: Section<VaultStatus>,
}

/// How long the result of probing the apps is reused. Probing sends one
/// request per app, so it must not run once per page view.
const APPS_TTL: Duration = Duration::from_secs(15);

pub struct Service {
    providers: Providers,
    declared_apps: Vec<AppEntry>,
    limit: Duration,
    apps_cache: Mutex<Option<(Instant, Section<Vec<App>>)>>,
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
            limit,
            apps_cache: Mutex::new(None),
        }
    }

    pub async fn overview(&self) -> Overview {
        let p = &self.providers;
        let (machines, alerts, checks, apps) = tokio::join!(
            section(p.machines.as_ref().map(|m| m.machines()), self.limit),
            section(p.alerts.as_ref().map(|a| a.alerts()), self.limit),
            section(p.checks.as_ref().map(|c| c.checks()), self.limit),
            self.apps(),
        );
        let attention = attention(&machines, &alerts, &checks, &apps);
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

    /// The apps and whether each answers, probed at most once every `APPS_TTL`.
    pub async fn apps(&self) -> Section<Vec<App>> {
        // The lock is held while probing, so concurrent page views share one round.
        let mut cache = self.apps_cache.lock().await;
        if let Some((probed_at, apps)) = cache.as_ref() {
            if probed_at.elapsed() < APPS_TTL {
                return apps.clone();
            }
        }
        let apps = self.probe_apps().await;
        *cache = Some((Instant::now(), apps.clone()));
        apps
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
    items.sort_by_key(|item| match item.severity {
        Health::Down => 0,
        Health::Degraded => 1,
        Health::Unknown => 2,
        Health::Up => 3,
    });
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use paapeos_core::ports::ProviderError;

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

    #[test]
    fn addresses_are_compared_by_host() {
        assert!(same_address("http://a.test/", "https://A.test/path"));
        assert!(!same_address("http://a.test", "http://b.test"));
    }
}
