//! The service registry: every service of the homelab is declared once, and
//! the modules, the apps and the map for people and agents follow from it.
//!
//! The types here describe the registry; building it from the configuration
//! is the job of the adapters (`paapeos-providers`).

use crate::model::{Health, Module};
use serde::{Deserialize, Serialize};

/// What a service can give paapeOS.
///
/// Each capability is served by one read port of [`crate::ports`]:
/// `Machines` by [`MachineProvider`](crate::ports::MachineProvider), `Alerts`
/// by [`AlertProvider`](crate::ports::AlertProvider), and so on. Probing apps
/// and resolving names ([`AppProber`](crate::ports::AppProber),
/// [`DnsClient`](crate::ports::DnsClient)) are built in and are not
/// capabilities of a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Capability {
    /// Machines and their filesystems.
    Machines,
    /// Alerts that are firing.
    Alerts,
    /// Results of health checks.
    Checks,
    /// Cluster nodes, workloads and the apps the cluster exposes.
    Cluster,
    /// Replicated storage volumes.
    Volumes,
    /// Machine-learning models a server holds or serves.
    Models,
    /// The status of a password vault (never its secrets).
    Vault,
    /// Repositories of a code host.
    Code,
    /// Libraries and playback of a media server.
    Media,
    /// What a download client or a media manager is fetching.
    Downloads,
    /// What a media manager monitors and does not have yet.
    Wanted,
    /// Requests for films and series waiting for approval.
    Requests,
    /// The devices of a smart home, and the few actions on them (ADR 26).
    Home,
    /// A person's own inbox (ADR 26): never shown to anyone else, and never
    /// granted to an app.
    Messages,
    /// A game library: platforms and games.
    Games,
    /// A person's own photo library (ADR 29): shown only to that person,
    /// never read by an app.
    Photos,
    /// An image generator: its models, jobs and results (ADR 29).
    Images,
    /// A DNS filter (ad blocking): its state, local records and lists.
    DnsFilter,
    /// A way into the lab from outside (a mesh, a tunnel): its devices.
    Access,
    /// A firewall's zones, rules and port forwards, read only.
    Firewall,
    /// A capability this build does not know, sent by a newer server. It is
    /// not in [`Capability::ALL`], feeds no module and no adapter has it.
    #[serde(other)]
    Unknown,
}

impl Capability {
    /// Every capability, in the order the API lists them.
    pub const ALL: [Capability; 20] = [
        Capability::Machines,
        Capability::Alerts,
        Capability::Checks,
        Capability::Cluster,
        Capability::Volumes,
        Capability::Models,
        Capability::Vault,
        Capability::Code,
        Capability::Media,
        Capability::Downloads,
        Capability::Wanted,
        Capability::Requests,
        Capability::Home,
        Capability::Messages,
        Capability::Games,
        Capability::Photos,
        Capability::Images,
        Capability::DnsFilter,
        Capability::Access,
        Capability::Firewall,
    ];

    /// The name of the capability in the JSON API and in error messages.
    #[must_use]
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
            Capability::Downloads => "downloads",
            Capability::Wanted => "wanted",
            Capability::Requests => "requests",
            Capability::Home => "home",
            Capability::Messages => "messages",
            Capability::Games => "games",
            Capability::Photos => "photos",
            Capability::Images => "images",
            Capability::DnsFilter => "dns_filter",
            Capability::Access => "access",
            Capability::Firewall => "firewall",
            Capability::Unknown => "unknown",
        }
    }

    /// The modules this capability feeds.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::model::Module;
    /// use paapeos_core::service::Capability;
    ///
    /// assert_eq!(Capability::Volumes.modules(), &[Module::Storage]);
    /// ```
    #[must_use]
    pub fn modules(self) -> &'static [Module] {
        match self {
            Capability::Machines => &[Module::Infra, Module::Storage],
            Capability::Alerts | Capability::Checks => &[Module::Monitoring],
            Capability::Cluster => &[Module::Infra, Module::Apps, Module::Agents],
            Capability::Volumes => &[Module::Storage],
            Capability::Models => &[Module::Ml],
            Capability::Vault => &[Module::Vault],
            Capability::Code => &[Module::Code],
            Capability::Media
            | Capability::Downloads
            | Capability::Wanted
            | Capability::Requests => &[Module::Media],
            // A declared section shows it (ADR 26); its screen, as every
            // declared section's, is under the apps.
            Capability::Home | Capability::Messages | Capability::Games => &[Module::Apps],
            // The Studio's section shows it (ADR 29); its screen, as every
            // declared section's, is under the apps.
            Capability::Photos | Capability::Images => &[Module::Apps],
            Capability::DnsFilter | Capability::Access | Capability::Firewall => &[Module::Network],
            Capability::Unknown => &[],
        }
    }

    /// Whether several services may provide it at the same time.
    ///
    /// Models, code and the media capabilities are lists of sources; the
    /// others describe one installation and take a single provider.
    #[must_use]
    pub fn many(self) -> bool {
        matches!(
            self,
            Capability::Models
                | Capability::Code
                | Capability::Media
                | Capability::Downloads
                | Capability::Wanted
                | Capability::Requests
                | Capability::Messages
                | Capability::Games
                | Capability::Photos
                | Capability::Images
                | Capability::DnsFilter
                | Capability::Access
                | Capability::Firewall
        )
    }

    /// Whether an installed app may be granted it. A person's own data
    /// (photos, messages) never is: it belongs to its person, not to the server.
    #[must_use]
    pub fn grantable(self) -> bool {
        // A generator's jobs carry people's prompts; it is not an app's.
        !matches!(
            self,
            Capability::Photos | Capability::Images | Capability::Messages | Capability::Unknown
        )
    }
}

/// One service, as the registry knows it after its adapter was built.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceInfo {
    /// The unique, lowercase id from the configuration.
    pub id: String,
    /// The name people read; the id when none was given.
    pub name: String,
    /// The adapter that talks to it, such as `prometheus`.
    pub adapter: String,
    /// What it actually provides; may be part of what its adapter can.
    pub capabilities: Vec<Capability>,
    /// The modules that show data from this service.
    pub modules: Vec<Module>,
    /// Its address, when it has one.
    pub url: Option<String>,
    /// Where it runs, in the owner's words: a machine, a cluster, a namespace.
    pub runs_on: Option<String>,
    /// The address asked to learn whether the service answers.
    #[serde(skip)]
    pub health_url: Option<String>,
}

/// A service and whether it answers right now. In JSON, the fields of
/// [`ServiceInfo`] and `health` side by side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceStatus {
    /// The service.
    #[serde(flatten)]
    pub service: ServiceInfo,
    /// Whether it answered its health address; `unknown` without one.
    pub health: Health,
}

/// Whether an adapter reads the service's `token_file`.
///
/// A `token_file` set on a service whose adapter does not read one is refused
/// when the configuration is loaded, so a token is never ignored in silence.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TokenUse {
    /// It never sends a token; `token_file` is refused.
    #[default]
    None,
    /// It sends the token when `token_file` is set.
    Optional,
    /// It cannot work without `token_file`.
    Required,
    /// A use this build does not know, sent by a newer server. The kernel
    /// never uses it.
    #[serde(other)]
    Unknown,
}

/// A kind of service paapeOS knows how to talk to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdapterInfo {
    /// The value of `adapter` in the configuration, such as `hf-hub`.
    pub name: String,
    /// One sentence on what it reads.
    pub summary: String,
    /// Everything it can provide.
    pub capabilities: Vec<Capability>,
    /// Whether a service of this kind must have a `url`.
    pub needs_url: bool,
    /// The keys accepted under `options`.
    pub options: Vec<String>,
    /// Whether it reads `token_file`.
    #[serde(default)]
    pub token: TokenUse,
}

/// The modules fed by a set of capabilities, each once, in a stable order.
///
/// # Examples
///
/// ```
/// use paapeos_core::model::Module;
/// use paapeos_core::service::{modules_of, Capability};
///
/// let modules = modules_of(&[Capability::Machines, Capability::Volumes]);
/// assert_eq!(modules, vec![Module::Infra, Module::Storage]);
/// ```
#[must_use]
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
    fn a_capability_from_a_newer_server_is_unknown() {
        fn read<T: serde::de::DeserializeOwned>(word: &str) -> T {
            serde_json::from_value(serde_json::Value::String(word.into())).unwrap()
        }
        let capability: Capability = read("backups");
        assert_eq!(capability, Capability::Unknown);
        assert!(capability.modules().is_empty() && !Capability::ALL.contains(&capability));
        let token: TokenUse = read("rotating");
        assert_eq!(token, TokenUse::Unknown);
    }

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
