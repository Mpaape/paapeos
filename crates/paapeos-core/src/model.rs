use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Up,
    Degraded,
    Down,
    Unknown,
}

impl Health {
    fn rank(self) -> u8 {
        match self {
            Health::Up => 0,
            Health::Unknown => 1,
            Health::Degraded => 2,
            Health::Down => 3,
        }
    }

    /// The worse of two states.
    pub fn worst(self, other: Health) -> Health {
        if other.rank() > self.rank() {
            other
        } else {
            self
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Health::Up => "up",
            Health::Degraded => "degraded",
            Health::Down => "down",
            Health::Unknown => "unknown",
        }
    }

    /// The translation key of the state's name.
    pub fn text_key(self) -> &'static str {
        match self {
            Health::Up => "health.up",
            Health::Degraded => "health.degraded",
            Health::Down => "health.down",
            Health::Unknown => "health.unknown",
        }
    }
}

/// The modules of paapeOS. Each one is a screen and a JSON endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Module {
    Overview,
    Apps,
    Media,
    Code,
    Agents,
    Infra,
    Storage,
    Network,
    Monitoring,
    Ml,
    Vault,
    Services,
}

impl Module {
    pub const ALL: [Module; 12] = [
        Module::Overview,
        Module::Apps,
        Module::Media,
        Module::Code,
        Module::Agents,
        Module::Infra,
        Module::Storage,
        Module::Network,
        Module::Monitoring,
        Module::Ml,
        Module::Vault,
        Module::Services,
    ];

    pub fn slug(self) -> &'static str {
        match self {
            Module::Overview => "overview",
            Module::Apps => "apps",
            Module::Media => "media",
            Module::Code => "code",
            Module::Agents => "agents",
            Module::Network => "network",
            Module::Infra => "infra",
            Module::Storage => "storage",
            Module::Monitoring => "monitoring",
            Module::Ml => "ml",
            Module::Vault => "vault",
            Module::Services => "services",
        }
    }

    pub fn path(self) -> &'static str {
        match self {
            Module::Overview => "/",
            Module::Apps => "/apps",
            Module::Media => "/media",
            Module::Code => "/code",
            Module::Agents => "/agents",
            Module::Network => "/network",
            Module::Infra => "/infra",
            Module::Storage => "/storage",
            Module::Monitoring => "/monitoring",
            Module::Ml => "/ml",
            Module::Vault => "/vault",
            Module::Services => "/services",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Module> {
        Module::ALL.into_iter().find(|module| module.slug() == slug)
    }

    /// The translation key of the module's name.
    pub fn text_key(self) -> &'static str {
        match self {
            Module::Overview => "nav.overview",
            Module::Apps => "nav.apps",
            Module::Media => "nav.media",
            Module::Code => "nav.code",
            Module::Agents => "nav.agents",
            Module::Network => "nav.network",
            Module::Infra => "nav.infra",
            Module::Storage => "nav.storage",
            Module::Monitoring => "nav.monitoring",
            Module::Ml => "nav.ml",
            Module::Vault => "nav.vault",
            Module::Services => "nav.services",
        }
    }
}

/// A physical or virtual machine that reports system metrics.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Machine {
    pub name: String,
    pub instance: String,
    pub up: bool,
    pub cpu_percent: Option<f64>,
    pub memory_percent: Option<f64>,
    pub memory_total_bytes: Option<f64>,
    pub root_avail_bytes: Option<f64>,
    pub root_size_bytes: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Filesystem {
    pub machine: String,
    pub mountpoint: String,
    pub fstype: String,
    pub size_bytes: f64,
    pub avail_bytes: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Alert {
    pub name: String,
    pub severity: String,
    pub summary: String,
    pub since: String,
    pub labels: BTreeMap<String, String>,
}

/// One health check, as reported by a health-check provider.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Check {
    pub group: String,
    pub name: String,
    pub healthy: bool,
    pub response_ms: Option<u64>,
    pub checked_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ClusterNode {
    pub name: String,
    pub ready: bool,
    pub roles: Vec<String>,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Workload {
    pub namespace: String,
    pub name: String,
    pub kind: String,
    pub ready: u64,
    pub desired: u64,
}

impl Workload {
    pub fn health(&self) -> Health {
        if self.desired == 0 {
            Health::Unknown
        } else if self.ready >= self.desired {
            Health::Up
        } else if self.ready == 0 {
            Health::Down
        } else {
            Health::Degraded
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Volume {
    pub name: String,
    pub namespace: Option<String>,
    pub claim: Option<String>,
    pub size_bytes: Option<f64>,
    pub state: String,
    pub robustness: String,
    pub replicas: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AppSource {
    /// Listed in the configuration file.
    Declared,
    /// Found by a provider (for example a Kubernetes Ingress).
    Discovered,
}

/// Something a person opens: a web app reachable at a URL.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct App {
    pub name: String,
    pub url: String,
    pub category: String,
    pub source: AppSource,
    pub health: Health,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Model {
    pub id: String,
    pub owner: Option<String>,
    pub url: Option<String>,
    /// Bytes of this model actually stored on the source. A hub may list a
    /// model it mirrors without holding its files, so this is not the size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stored_bytes: Option<u64>,
    /// Bytes of everything the model has where it comes from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    /// The source's own word for the state of its copy (`ok`, `partial`, `syncing`...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy_state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VaultStatus {
    pub url: String,
    pub version: Option<String>,
}

/// A source code repository on a code host.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Repository {
    pub full_name: String,
    pub description: String,
    pub url: String,
    pub private: bool,
    pub updated_at: Option<String>,
    pub open_issues: u64,
}

/// A library of a media server.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Library {
    pub title: String,
    /// The server's own word for what it holds, such as `movie` or `show`.
    pub kind: String,
    pub items: Option<u64>,
}

/// Something a media server is playing right now.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Playback {
    pub title: String,
    pub user: Option<String>,
    pub player: Option<String>,
    pub state: Option<String>,
}

/// A long-running AI agent: an assistant, a coding agent, a memory server.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Agent {
    pub name: String,
    pub role: String,
    pub url: Option<String>,
    /// The `namespace/name` the configuration points at.
    pub workload_ref: Option<String>,
    /// That workload as the cluster reports it; `None` when it was not found.
    pub workload: Option<Workload>,
    pub health: Health,
}

/// What one DNS server said about one name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "result", content = "detail", rename_all = "snake_case")]
pub enum DnsOutcome {
    /// IPv4 addresses, sorted.
    Addresses(Vec<String>),
    /// The server answered that the name has no address.
    NotFound,
    /// The server did not give a usable answer.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DnsAnswer {
    pub resolver: String,
    pub outcome: DnsOutcome,
}

/// One name, as every configured DNS server resolves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DnsName {
    pub name: String,
    pub answers: Vec<DnsAnswer>,
    pub health: Health,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DnsResolver {
    pub name: String,
    pub address: String,
    pub health: Health,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worst_prefers_the_more_severe_state() {
        assert_eq!(Health::Up.worst(Health::Degraded), Health::Degraded);
        assert_eq!(Health::Down.worst(Health::Degraded), Health::Down);
        assert_eq!(Health::Up.worst(Health::Unknown), Health::Unknown);
        assert_eq!(Health::Up.worst(Health::Up), Health::Up);
    }

    #[test]
    fn workload_health_follows_ready_replicas() {
        let workload = |ready, desired| Workload {
            namespace: "n".to_string(),
            name: "w".to_string(),
            kind: "Deployment".to_string(),
            ready,
            desired,
        };
        assert_eq!(workload(2, 2).health(), Health::Up);
        assert_eq!(workload(1, 2).health(), Health::Degraded);
        assert_eq!(workload(0, 2).health(), Health::Down);
        assert_eq!(workload(0, 0).health(), Health::Unknown);
    }

    #[test]
    fn every_module_has_a_distinct_path() {
        let mut paths: Vec<_> = Module::ALL.iter().map(|m| m.path()).collect();
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), Module::ALL.len());
    }
}
