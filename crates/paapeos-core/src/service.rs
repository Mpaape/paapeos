//! The service registry: every service of the homelab is declared once, and
//! the modules, the apps and the map for people and agents follow from it.

use crate::model::{Health, Module};
use serde::{Deserialize, Serialize};

/// What a service can give paapeOS. Each capability is one port in `ports`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Capability {
    Machines,
    Alerts,
    Checks,
    Cluster,
    Volumes,
    Models,
    Vault,
    Code,
    Media,
}

impl Capability {
    pub const ALL: [Capability; 9] = [
        Capability::Machines,
        Capability::Alerts,
        Capability::Checks,
        Capability::Cluster,
        Capability::Volumes,
        Capability::Models,
        Capability::Vault,
        Capability::Code,
        Capability::Media,
    ];

    pub fn slug(self) -> &'static str {
        match self {
            Capability::Machines => "machines",
            Capability::Alerts => "alerts",
            Capability::Checks => "checks",
            Capability::Cluster => "cluster",
            Capability::Volumes => "volumes",
            Capability::Models => "models",
            Capability::Vault => "vault",
            Capability::Code => "code",
            Capability::Media => "media",
        }
    }

    /// The modules this capability feeds.
    pub fn modules(self) -> &'static [Module] {
        match self {
            Capability::Machines => &[Module::Infra, Module::Storage],
            Capability::Alerts | Capability::Checks => &[Module::Monitoring],
            Capability::Cluster => &[Module::Infra, Module::Apps, Module::Agents],
            Capability::Volumes => &[Module::Storage],
            Capability::Models => &[Module::Ml],
            Capability::Vault => &[Module::Vault],
            Capability::Code => &[Module::Code],
            Capability::Media => &[Module::Media],
        }
    }

    /// Whether several services may provide it at the same time.
    pub fn many(self) -> bool {
        matches!(
            self,
            Capability::Models | Capability::Code | Capability::Media
        )
    }
}

/// One service, as the registry knows it after its adapter was built.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceInfo {
    pub id: String,
    pub name: String,
    pub adapter: String,
    pub capabilities: Vec<Capability>,
    /// The modules that show data from this service.
    pub modules: Vec<Module>,
    pub url: Option<String>,
    /// Where it runs, in the owner's words: a machine, a cluster, a namespace.
    pub runs_on: Option<String>,
    /// The address asked to learn whether the service answers.
    #[serde(skip)]
    pub health_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceStatus {
    #[serde(flatten)]
    pub service: ServiceInfo,
    pub health: Health,
}

/// A kind of service paapeOS knows how to talk to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdapterInfo {
    pub name: String,
    pub summary: String,
    pub capabilities: Vec<Capability>,
    pub needs_url: bool,
    /// The keys accepted under `options`.
    pub options: Vec<String>,
}

/// The modules fed by a set of capabilities, each once, in a stable order.
pub fn modules_of(capabilities: &[Capability]) -> Vec<Module> {
    let mut modules: Vec<Module> = Vec::new();
    for capability in capabilities {
        for module in capability.modules() {
            if !modules.contains(module) {
                modules.push(*module);
            }
        }
    }
    modules
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_capability_feeds_a_module_and_has_a_distinct_slug() {
        let mut slugs: Vec<&str> = Capability::ALL.iter().map(|c| c.slug()).collect();
        slugs.sort_unstable();
        slugs.dedup();
        assert_eq!(slugs.len(), Capability::ALL.len());
        for capability in Capability::ALL {
            assert!(!capability.modules().is_empty(), "{}", capability.slug());
        }
    }

    #[test]
    fn modules_are_listed_once() {
        let modules = modules_of(&[Capability::Machines, Capability::Volumes]);
        assert_eq!(modules, vec![Module::Infra, Module::Storage]);
    }
}
