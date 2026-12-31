//! The service registry: every service of the homelab is declared once, and
//! the modules, the apps and the map for people and agents follow from it.
//!
//! The types here describe the registry; building it from the configuration
//! is the job of the adapters (`paapeos-providers`).

use crate::model::{Health, Module};
use crate::whereabouts::Found;
use serde::{Deserialize, Serialize};

/// What a service can give paapeOS.
///
/// Each capability is served by one read port of [`crate::ports`]:
/// `Machines` by [`MachineProvider`](crate::ports::MachineProvider), `Alerts`
/// by [`AlertProvider`](crate::ports::AlertProvider), and so on. Probing apps
/// and resolving names ([`AppProber`](crate::ports::AppProber),
/// [`DnsClient`](crate::ports::DnsClient)) are built in and are not
/// capabilities of a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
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
    /// Indexers of a media indexer manager: how many there are and which
    /// ones are failing.
    Indexers,
    /// Missing subtitles and health issues of a subtitle manager.
    Subtitles,
    /// Current throughput per network interface.
    Bandwidth,
    /// Speed test results of a speed test service.
    SpeedTests,
    /// Accounts and balances of a personal finance manager. Sensitive: shown
    /// only by a section the owner declares, to the audience it names
    /// (ADR 25).
    Finance,
    /// Body weight and workouts of a training log. Sensitive, as finance.
    Fitness,
    /// Books, comics and manga being read in a reading server.
    Reading,
    /// Unread entries of a feed reader.
    News,
    /// The devices of a smart home, and the few actions on them (ADR 26).
    Home,
    /// A person's own inbox (ADR 26): never shown to anyone else, and never
    /// granted to an app.
    Messages,
    /// A game library: platforms and games.
    Games,
    /// Computers that stream games (ADR 50): off, free or busy, and woken
    /// up.
    #[serde(rename = "gaming-computers")]
    GamingComputers,
    /// Consoles behind a video converter (ADR 61): the profile it has loaded
    /// and how it draws.
    Consoles,
    /// Projects on a code host (ADR 37): milestones, issues, pull requests
    /// with their checks, and releases of the repositories the owner named.
    Projects,
    /// A person's own photo library (ADR 29): shown only to that person,
    /// never read by an app.
    Photos,
    /// An image generator: its models, jobs and results (ADR 29).
    Images,
    /// Folders of files (ADR 36): each source is one person's or shared
    /// with the people it names, never read by an app.
    Files,
    /// A DNS filter (ad blocking): its state, local records and lists.
    DnsFilter,
    /// A way into the lab from outside (a mesh, a tunnel): its devices.
    Access,
    /// A firewall's zones, rules and port forwards, read only.
    Firewall,
    /// Who issues the house's certificates, and what they issued (ADR 33).
    Certificates,
    /// The routes a reverse proxy or a tunnel publishes (ADR 33).
    Routes,
    /// The container images and packages a repository holds (ADR 91).
    Packages,
    /// Video links are handed to a video application on the person's device
    /// (ADR 54). The server reads nothing for it: that the service is listed
    /// is the whole of it.
    #[serde(rename = "video-links")]
    VideoLinks,
    /// A capability this build does not know, sent by a newer server. It is
    /// not in [`Capability::ALL`], feeds no module and no adapter has it.
    #[serde(other)]
    Unknown,
}

impl Capability {
    /// Every capability that feeds a built-in module or a section of the
    /// system, in the order the API lists them. The personal ones are in
    /// [`Capability::PERSONAL`].
    pub const ALL: [Capability; 32] = [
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
        Capability::Indexers,
        Capability::Subtitles,
        Capability::Bandwidth,
        Capability::SpeedTests,
        Capability::Home,
        Capability::Messages,
        Capability::Games,
        Capability::GamingComputers,
        Capability::Consoles,
        Capability::Projects,
        Capability::Photos,
        Capability::Images,
        Capability::Files,
        Capability::DnsFilter,
        Capability::Access,
        Capability::Firewall,
        Capability::Certificates,
        Capability::Routes,
        Capability::Packages,
        Capability::VideoLinks,
    ];

    /// Every personal capability: each feeds no module, and a declared
    /// section shows it (ADR 25).
    pub const PERSONAL: [Capability; 4] = [
        Capability::Finance,
        Capability::Fitness,
        Capability::Reading,
        Capability::News,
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
            Capability::Indexers => "indexers",
            Capability::Subtitles => "subtitles",
            Capability::Bandwidth => "bandwidth",
            Capability::SpeedTests => "speed_tests",
            Capability::Finance => "finance",
            Capability::Fitness => "fitness",
            Capability::Reading => "reading",
            Capability::News => "news",
            Capability::Home => "home",
            Capability::Messages => "messages",
            Capability::Games => "games",
            Capability::GamingComputers => "gaming-computers",
            Capability::Consoles => "consoles",
            Capability::Projects => "projects",
            Capability::Photos => "photos",
            Capability::Images => "images",
            Capability::Files => "files",
            Capability::DnsFilter => "dns_filter",
            Capability::Access => "access",
            Capability::Firewall => "firewall",
            Capability::Certificates => "certificates",
            Capability::Routes => "routes",
            Capability::Packages => "packages",
            Capability::VideoLinks => "video-links",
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
            | Capability::Requests
            | Capability::Indexers
            | Capability::Subtitles
            | Capability::VideoLinks => &[Module::Media],
            Capability::Bandwidth | Capability::SpeedTests => &[Module::Networking],
            // Personal capabilities feed no module: a declared section shows
            // them (ADR 25).
            Capability::Finance | Capability::Fitness | Capability::Reading | Capability::News => {
                &[]
            }
            // A declared section shows it (ADR 26); its screen, as every
            // declared section's, is under the apps.
            Capability::Home
            | Capability::Messages
            | Capability::Games
            | Capability::GamingComputers
            | Capability::Consoles => &[Module::Apps],
            // A declared section shows it too (ADR 37).
            Capability::Projects => &[Module::Apps],
            // The Studio's section shows it (ADR 29); its screen, as every
            // declared section's, is under the apps.
            Capability::Photos | Capability::Images => &[Module::Apps],
            // The section `files` shows it (ADR 36).
            Capability::Files => &[Module::Apps],
            Capability::DnsFilter | Capability::Access | Capability::Firewall => &[Module::Network],
            Capability::Certificates | Capability::Routes => &[Module::Security],
            // In the group of the infrastructure (ADR 91).
            Capability::Packages => &[Module::Infra],
            Capability::Unknown => &[],
        }
    }

    /// Whether several services may provide it at the same time.
    ///
    /// Every capability is a list of sources, joined by the use cases,
    /// except the vault, which describes one installation (ADR 24).
    #[must_use]
    pub fn many(self) -> bool {
        !matches!(self, Capability::Vault | Capability::Home)
    }

    /// Whether an installed app may be granted it. A person's own data
    /// (photos, messages, money, health, reading) never is: it belongs to its person,
    /// not to the server.
    #[must_use]
    pub fn grantable(self) -> bool {
        // A generator's jobs carry people's prompts; it is not an app's.
        !self.personal()
            && !matches!(
                self,
                Capability::Photos
                    | Capability::Images
                    | Capability::Files
                    | Capability::Messages
                    // Its names and who sent them are the administrator's,
                    // and no route gives an app a part of it (ADR 91).
                    | Capability::Packages
                    // Nothing is read from it, so there is nothing to grant.
                    | Capability::VideoLinks
                    | Capability::Unknown
            )
    }

    /// Whether it is personal: it feeds no built-in module, and only a
    /// declared section whose `shows` names it shows its data (ADR 25).
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::service::Capability;
    ///
    /// assert!(Capability::Finance.personal());
    /// assert!(!Capability::Media.personal() && !Capability::Unknown.personal());
    /// ```
    #[must_use]
    pub fn personal(self) -> bool {
        self != Capability::Unknown && self.modules().is_empty()
    }

    /// Whether its data is sensitive: a section that shows it admits nobody
    /// until the owner names who, never a reader who did not sign in, and no
    /// agent unless the owner said so; it never enters the context for
    /// agents, the logs or the audit's text (ADR 25). Apps are never
    /// granted it.
    #[must_use]
    pub fn sensitive(self) -> bool {
        matches!(self, Capability::Finance | Capability::Fitness)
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
    /// Whether `url` is a page for a person. An adapter whose address only
    /// serves an API or metrics says false: its icon opens its page in
    /// paapeOS, and the address is asked only to know whether it answers.
    #[serde(default = "url_is_page_default")]
    pub url_is_page: bool,
    /// Where it runs, in the owner's words: a machine, a cluster, a namespace.
    pub runs_on: Option<String>,
    /// Where its operator put it in the launcher (ADR 92); absent when only
    /// its kind says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<crate::shell::launcher::Shelf>,
    /// The address asked to learn whether the service answers.
    #[serde(skip)]
    pub health_url: Option<String>,
}

impl ServiceInfo {
    /// Whether it only reports the house's certificates: its place is
    /// Settings, Certificates.
    #[must_use]
    pub fn is_certificate_only(&self) -> bool {
        matches!(self.capabilities.as_slice(), [Capability::Certificates])
    }
}

/// Whether a service read from an older server has a page at its address.
fn url_is_page_default() -> bool {
    true
}

/// A service and whether it answers right now. In JSON, the fields of
/// [`ServiceInfo`] and `health` side by side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceStatus {
    /// The service.
    #[serde(flatten)]
    pub service: ServiceInfo,
    /// Whether it answered its health address, or, for a source of files,
    /// whether its root lists; `unknown` without either.
    pub health: Health,
    /// The machines it runs on now, and what a browser opens in place of its
    /// own address.
    #[serde(default, skip_serializing_if = "Found::is_empty")]
    pub found: Found,
    /// When it was asked, RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<String>,
    /// Whether an operator said it was stopped on purpose: that it does not
    /// answer is then no alarm.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_purpose: bool,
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

/// Whether the product behind an adapter tells people apart, as it comes.
///
/// paapeOS decides who sees a service in paapeOS; who gets in at the
/// service's own address is up to the service, and this says what it can do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Accounts {
    /// The product has accounts of its own, so people can sign in separately
    /// there.
    Own,
    /// It does not tell people apart: one login, or none but paapeOS's.
    /// paapeOS reads it with one credential and shows only what is granted.
    Shared,
    /// As it comes, it asks nobody to sign in: anyone who reaches the
    /// address gets in.
    None,
    /// Not known: the adapter serves several products, or the product's
    /// documentation does not say. Also what a newer server says that this
    /// build does not know.
    #[default]
    #[serde(other)]
    Unknown,
}

impl Accounts {
    /// The word used in JSON, in the reference and in the keys of texts.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Accounts::Own => "own",
            Accounts::Shared => "shared",
            Accounts::None => "none",
            Accounts::Unknown => "unknown",
        }
    }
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
    /// Whether the product itself tells people apart.
    #[serde(default)]
    pub accounts: Accounts,
}

/// Whether a name, label or address says it is about backups, in the
/// languages the owner may write it in.
///
/// # Examples
///
/// ```
/// use paapeos_core::service::says_backup;
///
/// assert!(says_backup("NightlyBackups"));
/// assert!(says_backup("offsite-copies"));
/// assert!(says_backup("Cópias"));
/// // A name that only begins with the word is another thing.
/// assert!(!says_backup("Copyshop"));
/// ```
#[must_use]
pub fn says_backup(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("backup")
        || lower
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| ["copia", "cópia", "copias", "cópias", "copy", "copies"].contains(&word))
}

/// Whether `service` is a program whose icon opens a backup page and not a
/// panel of its own: a web address whose id, name or adapter says backup.
#[must_use]
pub fn is_backup_page(service: &ServiceInfo) -> bool {
    service
        .url
        .as_deref()
        .is_some_and(crate::config::is_http_url)
        && service.url_is_page
        && (says_backup(&service.id) || says_backup(&service.name) || says_backup(&service.adapter))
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
    fn every_capability_travels_as_its_slug() {
        for capability in Capability::ALL.into_iter().chain(Capability::PERSONAL) {
            let word = serde_json::Value::String(capability.slug().into());
            assert_eq!(serde_json::to_value(capability).unwrap(), word);
        }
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
    fn personal_capabilities_feed_no_module_and_have_their_own_slugs() {
        let mut slugs: Vec<&str> = Capability::ALL
            .iter()
            .chain(Capability::PERSONAL.iter())
            .map(|c| c.slug())
            .collect();
        slugs.sort_unstable();
        slugs.dedup();
        assert_eq!(
            slugs.len(),
            Capability::ALL.len() + Capability::PERSONAL.len()
        );
        for capability in Capability::PERSONAL {
            assert!(capability.personal(), "{}", capability.slug());
            assert!(capability.many(), "{}", capability.slug());
        }
        assert!(Capability::ALL
            .iter()
            .all(|c| !c.personal() && !c.sensitive()));
    }

    #[test]
    fn modules_are_listed_once() {
        let modules = modules_of(&[Capability::Machines, Capability::Volumes]);
        assert_eq!(modules, vec![Module::Infra, Module::Storage]);
    }
}
