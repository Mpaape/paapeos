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
}

/// The modules of paapeOS. Each one is a screen and a JSON endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Module {
    Overview,
    Apps,
    Infra,
    Storage,
    Monitoring,
    Ml,
    Vault,
}

impl Module {
    pub const ALL: [Module; 7] = [
        Module::Overview,
        Module::Apps,
        Module::Infra,
        Module::Storage,
        Module::Monitoring,
        Module::Ml,
        Module::Vault,
    ];

    pub fn slug(self) -> &'static str {
        match self {
            Module::Overview => "overview",
            Module::Apps => "apps",
            Module::Infra => "infra",
            Module::Storage => "storage",
            Module::Monitoring => "monitoring",
            Module::Ml => "ml",
            Module::Vault => "vault",
        }
    }

    pub fn path(self) -> &'static str {
        match self {
            Module::Overview => "/",
            Module::Apps => "/apps",
            Module::Infra => "/infra",
            Module::Storage => "/storage",
            Module::Monitoring => "/monitoring",
            Module::Ml => "/ml",
            Module::Vault => "/vault",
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

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Model {
    pub id: String,
    pub owner: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VaultStatus {
    pub url: String,
    pub version: Option<String>,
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
    fn every_module_has_a_distinct_path() {
        let mut paths: Vec<_> = Module::ALL.iter().map(|m| m.path()).collect();
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), Module::ALL.len());
    }
}
