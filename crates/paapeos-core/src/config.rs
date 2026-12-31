//! The configuration file. Everything environment-specific lives here, so the
//! same binary runs on any homelab.
//!
//! This module reads the kernel's part of the file: services, apps, agents,
//! the inventory, the network checks and the context for agents. Sections
//! that only an edge needs (`[server]`, `[http]`, the deprecated
//! `[providers]`) are read by the crate that needs them and taken out of the
//! file before it gets here (ADR 3).
//!
//! # Examples
//!
//! ```
//! use paapeos_core::config::Config;
//!
//! let config = Config::from_toml(r#"
//!     [[services]]
//!     id = "metrics"
//!     adapter = "prometheus"
//!     url = "http://prometheus.homelab.example:9090"
//!
//!     [[apps]]
//!     name = "Wiki"
//!     url = "https://wiki.homelab.example"
//! "#).unwrap();
//! assert_eq!(config.services[0].display_name(), "metrics");
//! assert_eq!(config.apps[0].category, "apps");
//! ```

use crate::model::WorkloadRef;
use crate::pool::PoolSettings;
use crate::sections::{SectionCatalog, SectionDeclaration};
use crate::shell::launcher::Shelf;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

/// Why a configuration file was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigError {
    /// The file is not valid TOML, has an unknown key or a value of the wrong type.
    #[error("invalid configuration: {0}")]
    Parse(String),
    /// The file parses, but a value breaks a rule (a URL without a scheme,
    /// a service id used twice...). The message names the key.
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

/// The part of the configuration file the kernel reads.
///
/// The file also holds sections for the edges (`[server]` for the web
/// interface, `[http]` for the outbound adapters, the deprecated
/// `[providers]`); the composition root takes those out before handing the
/// rest to [`Config::from_table`], so the kernel never learns about HTTP.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// `[[services]]`: the service registry.
    #[serde(default)]
    pub services: Vec<ServiceEntry>,
    /// `[[apps]]`: web apps that are not discovered.
    #[serde(default)]
    pub apps: Vec<AppEntry>,
    /// `[[agents]]`: long-running AI agents.
    #[serde(default)]
    pub agents: Vec<AgentEntry>,
    /// The machines and devices of the installation, as the owner describes them.
    #[serde(default)]
    pub inventory: Vec<HostEntry>,
    /// Physical or logical links between inventory entries.
    #[serde(default)]
    pub topology: crate::topology::TopologySettings,
    /// `[network]`: the DNS servers to compare.
    #[serde(default)]
    pub network: Network,
    /// `[networking]`: ports and network health checks to probe.
    #[serde(default)]
    pub networking: Networking,
    /// `[context]`: what the document for agents adds.
    #[serde(default)]
    pub context: Context,
    /// `[actions]`: which actions are switched on, and where.
    #[serde(default)]
    pub actions: Actions,
    /// `[pool]`: the machine pool, its clocks and its profiles. Off by
    /// default.
    #[serde(default)]
    pub pool: PoolSettings,
    /// `[[sections]]`: sections of the navigation besides the built-in ones.
    /// None by default.
    #[serde(default)]
    pub sections: Vec<SectionDeclaration>,
    /// `[app_platform]`: whether apps may be installed, and where an app
    /// served over HTTP may live. Off by default.
    #[serde(default)]
    pub app_platform: AppPlatform,
    /// `[events]`: how many events the event log keeps.
    #[serde(default)]
    pub events: Events,
    /// `[comms]`: the communications layer (ADR 18). Off by default, so an
    /// installation without it sends nothing and behaves as before.
    #[serde(default)]
    pub comms: crate::comms::CommsSettings,
    /// `[home]`: which smart-home devices may be acted on (ADR 26). None by
    /// default, so the home is read-only.
    #[serde(default)]
    pub home: crate::home::HomeSettings,
    /// `[studio]`: the Studio's workflows, presets, engines and projects
    /// (ADR 29). Empty by default.
    #[serde(default)]
    pub studio: crate::studio::StudioSettings,
    /// `[updates]`: what is installed, newer and vulnerable, and fixing it
    /// (ADR 34). Off by default; read-only until `apply` is on.
    #[serde(default)]
    pub updates: crate::updates::UpdatesSettings,
    /// `[interface]`: the default theme and the sections' order and
    /// visibility (ADR 30).
    #[serde(default)]
    pub interface: crate::settings::Interface,
    /// `[exposure]`: the house's names and networks, and whether a reach
    /// may be applied (ADR 33). Nothing applied by default.
    #[serde(default)]
    pub exposure: crate::exposure::Settings,
    /// `[access]`: who may discover, open, read or operate one service, one
    /// installed app or one link (ADR 49). Empty by default: the role
    /// decides.
    #[serde(default)]
    pub access: crate::access::AccessPolicy,
    /// `[forward_auth]`: the applications whose reverse proxy asks paapeOS
    /// who may pass (ADR 85). Absent by default: nothing is answered.
    #[serde(default)]
    pub forward_auth: Option<crate::forward_auth::ForwardAuth>,
    /// `[openid_provider]`: the applications that sign people in with paapeOS
    /// (ADR 85). Absent by default: nothing is answered.
    #[serde(default)]
    pub openid_provider: Option<crate::openid::OpenIdProvider>,
}

/// `[app_platform]`: installed apps (ADR 13, ADR 14). Off by default, so an
/// installation from before 0.10 behaves the same.
///
/// # Examples
///
/// ```
/// use paapeos_core::config::Config;
///
/// let config = Config::from_toml(
///     "[app_platform]\nenabled = true\nallowed_hosts = [\"192.0.2.40:8080\"]\n",
/// ).unwrap();
/// assert!(config.app_platform.enabled);
/// assert!(config.app_platform.allows_host("192.0.2.40:8080"));
/// assert!(!config.app_platform.allows_host("192.0.2.41:8080"));
/// assert!(!Config::default().app_platform.enabled);
/// ```
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppPlatform {
    /// Whether operators may install apps. `false` (the default) refuses
    /// every install; apps installed before keep their records but are not
    /// contacted.
    #[serde(default)]
    pub enabled: bool,
    /// The only places an app served over HTTP may live, as `host` or
    /// `host:port` (`192.0.2.40:8080`, `finance.example.com`). paapeOS
    /// contacts no other address for an app, so installing one cannot point
    /// the server at an arbitrary host. Empty refuses every app served over
    /// HTTP.
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
}

impl AppPlatform {
    /// Whether `authority` (`host` or `host:port`, lowercase) is one of
    /// [`allowed_hosts`](AppPlatform::allowed_hosts).
    #[must_use]
    pub fn allows_host(&self, authority: &str) -> bool {
        self.allowed_hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(authority))
    }
}

/// `[events]`: the event log (ADR 15).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Events {
    /// How many events the log keeps; the oldest are dropped beyond it. From
    /// 100 to 1 000 000, 10 000 by default. The audit log is separate and
    /// keeps everything.
    #[serde(default = "default_retention")]
    pub retention: u64,
    /// How many samples in a row must show a change of health, or of what
    /// needs attention, before it is told: from 1 to 10, 2 by default.
    #[serde(default = "default_confirm")]
    pub confirm: u32,
}

impl Default for Events {
    fn default() -> Events {
        Events {
            retention: default_retention(),
            confirm: default_confirm(),
        }
    }
}

fn default_retention() -> u64 {
    10_000
}

fn default_confirm() -> u32 {
    2
}

/// `[actions]`: what an operator may do. Everything is off by default.
///
/// Restarting is allowed per source: `[actions.allowed_scopes]` maps the id
/// of a `[[services]]` entry to the scopes (namespaces, projects…) whose
/// workloads an operator may restart. The older `restart_namespaces` is
/// still read, for every source, and `paaped --check` warns about it.
///
/// # Examples
///
/// ```
/// use paapeos_core::config::Config;
///
/// let config = Config::from_toml("[actions.allowed_scopes]\ncluster = [\"apps\"]\n").unwrap();
/// assert!(config.actions.may_restart_in("cluster", "apps"));
/// assert!(!config.actions.may_restart_in("cluster", "kube-system"));
/// assert!(!config.actions.may_restart_in("other", "apps"));
/// assert!(!Config::default().actions.may_restart_in("cluster", "apps"));
///
/// let older = Config::from_toml("[actions]\nrestart_namespaces = [\"apps\"]\n").unwrap();
/// assert!(older.actions.may_restart_in("cluster", "apps"));
/// assert_eq!(older.actions.deprecations().len(), 1);
/// ```
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Actions {
    /// Deprecated: the namespaces whose workloads an operator may restart,
    /// in every source. Use `allowed_scopes`.
    #[serde(default)]
    pub restart_namespaces: Vec<String>,
    /// Per source (a `[[services]]` id): the scopes whose workloads an
    /// operator may restart. Empty (the default) switches restarting off.
    #[serde(default)]
    pub allowed_scopes: BTreeMap<String, Vec<String>>,
}

impl Actions {
    /// Whether workloads of `scope` in `source` may be restarted.
    #[must_use]
    pub fn may_restart_in(&self, source: &str, scope: &str) -> bool {
        self.allowed_scopes
            .get(source)
            .is_some_and(|scopes| scopes.iter().any(|allowed| allowed == scope))
            || self
                .restart_namespaces
                .iter()
                .any(|allowed| allowed == scope)
    }

    /// Whether any restart is allowed at all.
    #[must_use]
    pub fn restarts_on(&self) -> bool {
        !self.restart_namespaces.is_empty()
            || self
                .allowed_scopes
                .values()
                .any(|scopes| !scopes.is_empty())
    }

    /// Sentences about keys that still work but should be rewritten, for
    /// `paaped --check` and the log at start.
    #[must_use]
    pub fn deprecations(&self) -> Vec<String> {
        if self.restart_namespaces.is_empty() {
            return Vec::new();
        }
        let list = self
            .restart_namespaces
            .iter()
            .map(|scope| format!("\"{scope}\""))
            .collect::<Vec<_>>()
            .join(", ");
        vec![format!(
            "[actions] restart_namespaces is deprecated and applies to every source; write [actions.allowed_scopes] <service id> = [{list}] instead"
        )]
    }
}

/// One `[[apps]]` entry: a web app that is not discovered.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppEntry {
    /// Its name.
    pub name: String,
    /// Where it answers; `http://` or `https://`.
    pub url: String,
    /// The group it is shown in; `apps` when not given.
    #[serde(default = "default_category")]
    pub category: String,
    /// Where it stands in the launcher (ADR 92); among the tools when not
    /// given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Shelf>,
}

fn default_category() -> String {
    "apps".to_string()
}

/// One service of the homelab: what it is, where it answers and which adapter
/// talks to it. See `docs/explanation/services-and-adapters.md`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceEntry {
    /// Short, unique, lowercase: it names the service in the API.
    pub id: String,
    /// The kind of service. `paaped --adapters` lists the ones available.
    pub adapter: String,
    /// The name people read; the id when not given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Where it answers; `http://` or `https://`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// File holding the token or key the adapter needs, when it needs one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_file: Option<PathBuf>,
    /// Where it runs, in your own words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runs_on: Option<String>,
    /// When set, the service is also listed among the apps, in this
    /// category, if its `url` is a page to open (`http://` or `https://`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Where it stands in the launcher (ADR 92); when not given, a source of
    /// files stands inside the files and any other service among the tools.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Shelf>,
    /// Path asked to learn whether the service answers. Defaults to `url` itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health_path: Option<String>,
    /// Settings only this adapter understands.
    #[serde(default, skip_serializing_if = "toml::Table::is_empty")]
    pub options: toml::Table,
}

/// A service option has a value of the wrong type.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum OptionError {
    /// The option is present with a value of the wrong type.
    #[error("options.{key} must be {expected}")]
    WrongType {
        /// The option's key.
        key: String,
        /// What it should have been, such as `a string`.
        expected: &'static str,
    },
}

impl ServiceEntry {
    /// The name people read: `name`, or the id.
    #[must_use]
    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id)
    }

    /// The address asked to learn whether the service answers: `url`
    /// followed by `health_path`, or `url` alone. `None` without a `url`.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::config::ServiceEntry;
    ///
    /// let entry = ServiceEntry {
    ///     id: "hub".into(),
    ///     adapter: "hf-hub".into(),
    ///     url: Some("http://hub.homelab.example/".into()),
    ///     health_path: Some("/readyz".into()),
    ///     ..ServiceEntry::default()
    /// };
    /// assert_eq!(entry.health_url().as_deref(), Some("http://hub.homelab.example/readyz"));
    /// ```
    ///
    /// `None` for an address that is not HTTP (`smb://`): whether it
    /// answers is not known, which is not the same as down.
    #[must_use]
    pub fn health_url(&self) -> Option<String> {
        let url = self.url.as_deref().filter(|url| is_http_url(url))?;
        Some(match &self.health_path {
            Some(path) => format!("{}{path}", url.trim_end_matches('/')),
            None => url.to_string(),
        })
    }

    /// The option `key` as text; `None` when it is not set.
    ///
    /// # Errors
    ///
    /// [`OptionError::WrongType`] when it is set to something else than a string.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::config::Config;
    ///
    /// let config = Config::from_toml(
    ///     "[[services]]\nid = \"hub\"\nadapter = \"hf-hub\"\n[services.options]\nauthor = \"me\"\nprivate = 1\n",
    /// ).unwrap();
    /// let hub = &config.services[0];
    /// assert_eq!(hub.string("author").unwrap().as_deref(), Some("me"));
    /// assert_eq!(hub.string("missing").unwrap(), None);
    /// assert!(hub.string("private").is_err());
    /// ```
    pub fn string(&self, key: &str) -> Result<Option<String>, OptionError> {
        match self.options.get(key) {
            None => Ok(None),
            Some(toml::Value::String(text)) => Ok(Some(text.clone())),
            Some(_) => Err(self.wrong(key, "a string")),
        }
    }

    /// The option `key` as `true` or `false`; `None` when it is not set.
    ///
    /// # Errors
    ///
    /// [`OptionError::WrongType`] when it is set to something else than a boolean.
    pub fn boolean(&self, key: &str) -> Result<Option<bool>, OptionError> {
        match self.options.get(key) {
            None => Ok(None),
            Some(toml::Value::Boolean(value)) => Ok(Some(*value)),
            Some(_) => Err(self.wrong(key, "true or false")),
        }
    }

    /// The option `key` as a whole number, zero or more; `None` when it is
    /// not set.
    ///
    /// # Errors
    ///
    /// [`OptionError::WrongType`] when it is set to something else.
    pub fn whole(&self, key: &str) -> Result<Option<u64>, OptionError> {
        let wrong = || self.wrong(key, "a whole number, zero or more");
        match self.options.get(key) {
            None => Ok(None),
            Some(toml::Value::Integer(value)) => {
                u64::try_from(*value).map(Some).map_err(|_| wrong())
            }
            Some(_) => Err(wrong()),
        }
    }

    /// The option `key` as a list of text; `None` when it is not set.
    ///
    /// # Errors
    ///
    /// [`OptionError::WrongType`] when it is set to something else than a
    /// list, or the list holds something else than strings.
    pub fn strings(&self, key: &str) -> Result<Option<Vec<String>>, OptionError> {
        let Some(value) = self.options.get(key) else {
            return Ok(None);
        };
        let toml::Value::Array(items) = value else {
            return Err(self.wrong(key, "a list of strings"));
        };
        let mut texts = Vec::with_capacity(items.len());
        for item in items {
            match item {
                toml::Value::String(text) => texts.push(text.clone()),
                _ => return Err(self.wrong(key, "a list of strings")),
            }
        }
        Ok(Some(texts))
    }

    /// The option `key` as a table whose values are lists of strings, or
    /// `None` when it is not set.
    ///
    /// # Errors
    ///
    /// [`OptionError::WrongType`] when it is set to something else.
    pub fn string_lists(
        &self,
        key: &str,
    ) -> Result<Option<BTreeMap<String, Vec<String>>>, OptionError> {
        self.options
            .get(key)
            .map(|value| {
                value
                    .clone()
                    .try_into()
                    .map_err(|_| self.wrong(key, "a table of lists of strings"))
            })
            .transpose()
    }

    /// The option keys that are not in `known`, the keys an adapter accepts.
    #[must_use]
    pub fn unknown_options(&self, known: &[&str]) -> Vec<String> {
        self.options
            .keys()
            .filter(|key| !known.contains(&key.as_str()))
            .cloned()
            .collect()
    }

    fn wrong(&self, key: &str, expected: &'static str) -> OptionError {
        OptionError::WrongType {
            key: key.to_string(),
            expected,
        }
    }
}

/// What `/api/v1/context` adds to the live state.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    /// A Markdown file with what an agent cannot find out by itself: house
    /// rules, how to get access, known limits. Read on every request.
    pub notes_file: Option<PathBuf>,
}

/// One `[[agents]]` entry: a long-running AI agent.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentEntry {
    /// Its name.
    pub name: String,
    /// What the agent is for, in your own words.
    #[serde(default)]
    pub role: String,
    /// Where it answers, when it has an address.
    pub url: Option<String>,
    /// The workload that runs the agent: `scope/name` in any source, or
    /// `source/scope/name`.
    pub workload: Option<String>,
}

/// An agent's `workload`, read as (source, scope, name); the source is
/// `None` when it is `scope/name`, which matches that workload in any
/// source. `None` when it is neither form.
///
/// # Examples
///
/// ```
/// use paapeos_core::config::agent_workload;
///
/// assert_eq!(agent_workload("ai/assistant"), Some((None, "ai", "assistant")));
/// assert_eq!(agent_workload("lab/ai/assistant"), Some((Some("lab"), "ai", "assistant")));
/// assert_eq!(agent_workload("assistant"), None);
/// ```
#[must_use]
pub fn agent_workload(text: &str) -> Option<(Option<&str>, &str, &str)> {
    let parts: Vec<&str> = text.split('/').collect();
    let (source, scope, name) = match parts.as_slice() {
        [scope, name] => (None, *scope, *name),
        [source, scope, name] => (Some(*source), *scope, *name),
        _ => return None,
    };
    let valid = source.is_none_or(WorkloadRef::is_part)
        && WorkloadRef::is_part(scope)
        && WorkloadRef::is_part(name);
    valid.then_some((source, scope, name))
}

/// One machine or device. Only the name is required; everything else is what
/// the owner knows about it. Served as-is at `/api/v1/inventory`, so agents
/// can look a machine up instead of being told about it.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HostEntry {
    /// Its name, as people call it.
    pub name: String,
    /// Its network address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// What it is for: "cluster node", "NAS", "router"...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Its operating system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    /// What it is made of: processor, memory, disks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware: Option<String>,
    /// How to reach it: "ssh by key as root", "web UI only"... Never a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<String>,
    /// What runs on it, in the owner's words.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<String>,
    /// Anything else worth knowing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// The `[network]` section: which names to resolve on which DNS servers.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Network {
    /// DNS servers to compare.
    pub resolvers: Vec<ResolverEntry>,
    /// Names to resolve besides the hosts of the apps.
    pub names: Vec<String>,
    /// Resolve the host of every app on every DNS server.
    pub check_app_hosts: bool,
    /// Whether operators may read the query logs of the DNS filters: what
    /// each device asked for. `false` (the default) refuses the query
    /// route. Even when on, queries never reach the context for agents, the
    /// MCP tools, the logs or the audit log (ADR 28).
    pub query_log: bool,
    /// Whether operators may enrol devices through a way into the lab
    /// (a mesh, a tunnel). A new device can reach the lab from outside, so
    /// `false` (the default) refuses every enrolment; revoking a device is
    /// always allowed (ADR 28).
    pub remote_access: bool,
    /// Whether the network measures itself (ADR 94): the machines of the pool
    /// that are on the server's own network, and the server when it stands
    /// on it, time small echoes to the devices there, one machine at a time,
    /// so that the map shows where each is joined. `true` by default;
    /// `false` sends nothing and forgets what was measured.
    pub measure: bool,
    /// Networks to measure besides the server's own, as `192.0.2.0/24`:
    /// those of machines of the pool elsewhere. None by default.
    pub measure_networks: Vec<String>,
}

impl Default for Network {
    fn default() -> Self {
        Network {
            resolvers: Vec::new(),
            names: Vec::new(),
            check_app_hosts: true,
            query_log: false,
            remote_access: false,
            measure: true,
            measure_networks: Vec::new(),
        }
    }
}

impl Network {
    fn validate(&self) -> Result<(), String> {
        for network in &self.measure_networks {
            let parts = network.split_once('/').and_then(|(address, prefix)| {
                let address: std::net::Ipv4Addr = address.parse().ok()?;
                Some((u32::from(address), prefix.parse::<u32>().ok()?))
            });
            // What it names is the network, not a device of it.
            let whole = |(address, prefix): (u32, u32)| {
                (8..=30).contains(&prefix) && address << prefix == 0
            };
            if !parts.is_some_and(whole) {
                return Err(format!(
                    "network.measure_networks: \"{network}\" is not a network such as 192.0.2.0/24"
                ));
            }
        }
        Ok(())
    }
}

/// The `[networking]` section: the targets the Networking screen probes
/// itself, without an external service. Empty by default.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Networking {
    /// `[[networking.ports]]`: TCP ports to check whether they accept a connection.
    pub ports: Vec<PortCheckEntry>,
    /// `[[networking.health]]`: hosts and URLs to probe for reachability and latency.
    pub health: Vec<HealthCheckEntry>,
    /// `[networking.speedtest]`: the built-in speed test and its schedule.
    pub speedtest: SpeedTestSettings,
}

/// The `[networking.speedtest]` section: paapeOS's own speed test, scheduled
/// in the background. Off by default, so paapeOS makes no outbound call for
/// it unless the owner turns it on.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SpeedTestSettings {
    /// Whether the built-in test is scheduled and may be run.
    pub enabled: bool,
    /// Minutes between scheduled runs.
    pub interval_minutes: u64,
    /// HTTP(S) address that returns the download payload.
    pub download_url: Option<String>,
    /// HTTP(S) address that accepts the uploaded payload with POST.
    pub upload_url: Option<String>,
    /// Bytes downloaded at most before stopping.
    pub download_bytes: u64,
    /// Bytes uploaded.
    pub upload_bytes: u64,
    /// Time limit for each of the download and upload phases, in seconds.
    pub timeout_seconds: u64,
    /// Results kept in the history.
    pub retention: u64,
}

impl Default for SpeedTestSettings {
    fn default() -> Self {
        SpeedTestSettings {
            enabled: false,
            interval_minutes: 60,
            download_url: None,
            upload_url: None,
            download_bytes: 25_000_000,
            upload_bytes: 10_000_000,
            timeout_seconds: 60,
            retention: 100,
        }
    }
}

impl Networking {
    /// Checks names, hosts, ports and URLs.
    ///
    /// # Errors
    ///
    /// A sentence naming the first key that breaks a rule.
    pub fn validate(&self) -> Result<(), String> {
        let mut names = std::collections::HashSet::new();
        for (index, entry) in self.ports.iter().enumerate() {
            check_name("ports", index, &entry.name, &mut names)?;
            if !valid_probe_host(&entry.host) {
                return Err(format!(
                    "networking.ports[{index}].host \"{}\" is not a host name or address",
                    entry.host
                ));
            }
            if entry.port == 0 {
                return Err(format!(
                    "networking.ports[{index}].port must be from 1 to 65535"
                ));
            }
        }
        let mut names = std::collections::HashSet::new();
        for (index, entry) in self.health.iter().enumerate() {
            check_name("health", index, &entry.name, &mut names)?;
            match (&entry.url, &entry.host, entry.port) {
                (Some(url), None, None) => {
                    if !valid_probe_url(url) {
                        return Err(format!(
                            "networking.health[{index}].url must be an HTTP(S) address without credentials or a fragment"
                        ));
                    }
                }
                (None, Some(host), Some(port)) => {
                    if !valid_probe_host(host) {
                        return Err(format!(
                            "networking.health[{index}].host \"{host}\" is not a host name or address"
                        ));
                    }
                    if port == 0 {
                        return Err(format!(
                            "networking.health[{index}].port must be from 1 to 65535"
                        ));
                    }
                }
                _ => {
                    return Err(format!(
                        "networking.health[{index}] needs either url, or host and port"
                    ));
                }
            }
        }
        let speed = &self.speedtest;
        if !(1..=10_080).contains(&speed.interval_minutes) {
            return Err(
                "networking.speedtest.interval_minutes must be from 1 to 10080".to_string(),
            );
        }
        if !(10_000..=50_000_000).contains(&speed.download_bytes) {
            return Err(
                "networking.speedtest.download_bytes must be from 10000 to 50000000".to_string(),
            );
        }
        if !(10_000..=50_000_000).contains(&speed.upload_bytes) {
            return Err(
                "networking.speedtest.upload_bytes must be from 10000 to 50000000".to_string(),
            );
        }
        if !(5..=600).contains(&speed.timeout_seconds) {
            return Err("networking.speedtest.timeout_seconds must be from 5 to 600".to_string());
        }
        if !(1..=1000).contains(&speed.retention) {
            return Err("networking.speedtest.retention must be from 1 to 1000".to_string());
        }
        for (key, url) in [
            ("download_url", &speed.download_url),
            ("upload_url", &speed.upload_url),
        ] {
            if let Some(url) = url {
                if !valid_probe_url(url) {
                    return Err(format!(
                        "networking.speedtest.{key} must be an HTTP(S) address without credentials or a fragment"
                    ));
                }
            }
            if speed.enabled && url.is_none() {
                return Err(format!(
                    "networking.speedtest.{key} is required when the built-in speed test is enabled"
                ));
            }
        }
        Ok(())
    }
}

fn check_name(
    list: &str,
    index: usize,
    name: &str,
    seen: &mut std::collections::HashSet<String>,
) -> Result<(), String> {
    if name.trim().is_empty() || name.len() > 120 || name.chars().any(char::is_control) {
        return Err(format!(
            "networking.{list}[{index}].name must be 1 to 120 characters without control characters"
        ));
    }
    if !seen.insert(name.to_string()) {
        return Err(format!(
            "networking.{list}[{index}].name \"{name}\" is used more than once"
        ));
    }
    Ok(())
}

fn valid_probe_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 255
        && host.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']' | '%')
        })
}

fn valid_probe_url(url: &str) -> bool {
    if !is_http_url(url)
        || url.len() > 2048
        || url.contains(['#', '\\'])
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let authority = url
        .split_once("://")
        .map_or("", |(_, rest)| rest)
        .split(['/', '?'])
        .next()
        .unwrap_or_default();
    !authority.is_empty() && !authority.contains('@')
}

/// One `[[networking.ports]]` entry: a TCP port to check.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct PortCheckEntry {
    /// Its name, as shown.
    pub name: String,
    /// The host name or address.
    pub host: String,
    /// The TCP port, 1 to 65535.
    pub port: u16,
}

/// One `[[networking.health]]` entry: an HTTP(S) URL, or a host and TCP port.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct HealthCheckEntry {
    /// Its name, as shown.
    pub name: String,
    /// An HTTP(S) address to probe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// A host to open a TCP connection to; needs `port`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// The TCP port for `host`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

/// One `[[network.resolvers]]` entry: a DNS server to compare.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResolverEntry {
    /// Its name, as shown.
    pub name: String,
    /// IP address of the DNS server, optionally with a port (default 53).
    pub address: String,
}

/// Parses `192.0.2.1`, `192.0.2.1:5353` or `[2001:db8::1]:53`; port 53
/// when none is given. `None` for anything else, including host names.
///
/// # Examples
///
/// ```
/// use paapeos_core::config::resolver_address;
///
/// assert_eq!(resolver_address("10.0.0.53").unwrap().port(), 53);
/// assert_eq!(resolver_address("10.0.0.53:5353").unwrap().port(), 5353);
/// assert!(resolver_address("dns.homelab.example").is_none());
/// ```
#[must_use]
pub fn resolver_address(address: &str) -> Option<SocketAddr> {
    address.parse::<SocketAddr>().ok().or_else(|| {
        address
            .parse::<IpAddr>()
            .ok()
            .map(|ip| SocketAddr::new(ip, 53))
    })
}

impl Config {
    /// Parses and checks the kernel's part of a configuration file.
    ///
    /// Unknown keys are refused, so a typo never goes unnoticed. A full file
    /// with `[server]` or `[http]` must go through the composition root,
    /// which takes those out and calls [`Config::from_table`].
    ///
    /// # Errors
    ///
    /// [`ConfigError::Parse`] when the text is not valid TOML or does not fit
    /// the schema, [`ConfigError::Invalid`] when [`Config::validate`] refuses it.
    pub fn from_toml(raw: &str) -> Result<Config, ConfigError> {
        let table: toml::Table =
            toml::from_str(raw).map_err(|error| ConfigError::Parse(error.to_string()))?;
        Config::from_table(table)
    }

    /// The apps to list: `[[apps]]`, plus every service that asked to be
    /// listed among them with `category` and has a page to open, an
    /// `http://` or `https://` address. A source of files (`smb://`, a
    /// folder) is no app: it is shown by its section, never probed as one.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::config::Config;
    ///
    /// let config = Config::from_toml(
    ///     "[[services]]\nid = \"wiki\"\nadapter = \"forgejo\"\nurl = \"http://192.0.2.7\"\ncategory = \"docs\"\n",
    /// )?;
    /// assert_eq!(config.declared_apps()[0].category, "docs");
    ///
    /// let share = Config::from_toml(
    ///     "[[services]]\nid = \"family\"\nadapter = \"smb\"\nurl = \"smb://192.0.2.40/family\"\ncategory = \"files\"\n",
    /// )?;
    /// assert!(share.declared_apps().is_empty(), "a share is no page to open");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn declared_apps(&self) -> Vec<AppEntry> {
        let mut apps = self.apps.clone();
        for service in &self.services {
            let page = service.url.as_ref().filter(|url| is_http_url(url));
            if let (Some(category), Some(url)) = (&service.category, page) {
                apps.push(AppEntry {
                    name: service.display_name().to_string(),
                    url: url.clone(),
                    category: category.clone(),
                    place: service.place,
                });
            }
        }
        apps
    }

    /// Reads and checks an already parsed table, from which the composition
    /// root removed the sections that are not the kernel's.
    ///
    /// # Errors
    ///
    /// As [`Config::from_toml`].
    pub fn from_table(table: toml::Table) -> Result<Config, ConfigError> {
        // Read strictly: a key no type knows is refused with its path, even
        // in the types a client reads leniently from the API.
        let config: Config = crate::strict::toml_value(toml::Value::Table(table))
            .map_err(|error| ConfigError::Parse(error.to_string()))?;
        config.validate()?;
        Ok(config)
    }

    /// Checks the rules the schema cannot say: URLs start with `http://` or
    /// `https://`; service ids are unique, lowercase slugs; a `health_path`
    /// starts with `/`; agent workloads are `scope/name` or
    /// `source/scope/name`; resolvers are
    /// IP addresses.
    ///
    /// The composition root calls it again after adding services, so ids stay
    /// unique across everything that was merged in.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Invalid`] naming the first key that breaks a rule.
    pub fn validate(&self) -> Result<(), ConfigError> {
        SectionCatalog::new(self.sections.clone())
            .map_err(|error| ConfigError::Invalid(error.to_string()))?;
        self.comms.validate().map_err(ConfigError::Invalid)?;
        self.updates.validate().map_err(ConfigError::Invalid)?;
        self.home.validate().map_err(ConfigError::Invalid)?;
        self.network.validate().map_err(ConfigError::Invalid)?;
        self.topology
            .validate(&self.inventory)
            .map_err(ConfigError::Invalid)?;
        self.studio.validate().map_err(ConfigError::Invalid)?;
        self.access.validate().map_err(ConfigError::Invalid)?;
        if let Some(forward_auth) = &self.forward_auth {
            forward_auth.validate().map_err(ConfigError::Invalid)?;
        }
        if let Some(openid) = &self.openid_provider {
            openid.validate().map_err(ConfigError::Invalid)?;
        }
        self.exposure.validate().map_err(ConfigError::Invalid)?;
        self.interface
            .validate(&self.sections)
            .map_err(ConfigError::Invalid)?;
        if !(100..=1_000_000).contains(&self.events.retention) {
            return Err(ConfigError::Invalid(
                "events.retention must be from 100 to 1000000".to_string(),
            ));
        }
        if !(1..=10).contains(&self.events.confirm) {
            return Err(ConfigError::Invalid(
                "events.confirm must be from 1 to 10".to_string(),
            ));
        }
        for (index, host) in self.app_platform.allowed_hosts.iter().enumerate() {
            let valid = !host.is_empty()
                && host.len() <= 255
                && host
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
            if !valid {
                return Err(ConfigError::Invalid(format!(
                    "app_platform.allowed_hosts[{index}] must be a host or host:port, without a scheme or a path"
                )));
            }
        }
        let mut urls: Vec<(&str, &str)> = Vec::new();
        for app in &self.apps {
            urls.push(("apps.url", app.url.as_str()));
        }
        for service in &self.services {
            // A service's address may be of another scheme (a file share):
            // the registry checks each adapter's own (ADR 36).
            if let Some(url) = &service.url {
                if !is_url(url) {
                    return Err(ConfigError::Invalid(format!(
                        "services.url \"{url}\" is not an address (scheme://...)"
                    )));
                }
            }
            let valid_id = !service.id.is_empty()
                && service
                    .id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            if !valid_id {
                return Err(ConfigError::Invalid(format!(
                    "services.id \"{}\" must be lowercase letters, digits and hyphens",
                    service.id
                )));
            }
            if service
                .health_path
                .as_ref()
                .is_some_and(|path| !path.starts_with('/'))
            {
                return Err(ConfigError::Invalid(format!(
                    "services \"{}\": health_path must start with /",
                    service.id
                )));
            }
        }
        let mut ids: Vec<&str> = self.services.iter().map(|s| s.id.as_str()).collect();
        ids.sort_unstable();
        if let Some(pair) = ids.windows(2).find(|pair| pair[0] == pair[1]) {
            return Err(ConfigError::Invalid(format!(
                "services.id \"{}\" is used more than once",
                pair[0]
            )));
        }
        for namespace in &self.actions.restart_namespaces {
            if !WorkloadRef::is_cluster_name(namespace) || namespace.contains('.') {
                return Err(ConfigError::Invalid(format!(
                    "actions.restart_namespaces: \"{namespace}\" is not a namespace name"
                )));
            }
        }
        for agent in &self.agents {
            if let Some(url) = &agent.url {
                urls.push(("agents.url", url.as_str()));
            }
        }
        for (key, url) in urls {
            if !is_http_url(url) {
                return Err(ConfigError::Invalid(format!(
                    "{key} \"{url}\" must start with http:// or https://"
                )));
            }
        }
        for (source, scopes) in &self.actions.allowed_scopes {
            if !WorkloadRef::is_part(source) {
                return Err(ConfigError::Invalid(format!(
                    "actions.allowed_scopes: \"{source}\" is not a service id"
                )));
            }
            if let Some(scope) = scopes.iter().find(|scope| !WorkloadRef::is_part(scope)) {
                return Err(ConfigError::Invalid(format!(
                    "actions.allowed_scopes.{source}: \"{scope}\" is not a scope name"
                )));
            }
        }
        for agent in &self.agents {
            if let Some(workload) = &agent.workload {
                if agent_workload(workload).is_none() {
                    return Err(ConfigError::Invalid(format!(
                        "agents.workload \"{workload}\" must be scope/name or source/scope/name"
                    )));
                }
            }
        }
        for resolver in &self.network.resolvers {
            if resolver_address(&resolver.address).is_none() {
                return Err(ConfigError::Invalid(format!(
                    "network.resolvers.address \"{}\" must be an IP address, optionally with a port",
                    resolver.address
                )));
            }
        }
        self.networking.validate().map_err(ConfigError::Invalid)?;
        self.pool.validate().map_err(ConfigError::Invalid)?;
        Ok(())
    }
}

/// Whether `url` starts with `http://` or `https://`.
#[must_use]
pub fn is_http_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// Whether `url` starts with a scheme: lowercase letters, digits, `+`, `-`
/// or `.` after a letter, then `://`.
///
/// ```
/// use paapeos_core::config::is_url;
///
/// assert!(is_url("https://example.org"));
/// assert!(is_url("smb://192.0.2.10/share"));
/// assert!(!is_url("example.org") && !is_url("://x") && !is_url("1a://x"));
/// ```
#[must_use]
pub fn is_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    !rest.is_empty()
        && scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase())
        && scheme
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '+' | '-' | '.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_that_is_not_http_has_no_health_address() {
        let entry = ServiceEntry {
            id: "family".into(),
            adapter: "smb".into(),
            url: Some("smb://192.0.2.40/family".into()),
            ..ServiceEntry::default()
        };
        assert_eq!(entry.health_url(), None);
    }

    #[test]
    fn empty_file_is_a_valid_configuration() {
        let config = Config::from_toml("").expect("empty config");
        assert!(config.services.is_empty());
        assert!(config.apps.is_empty());
    }

    #[test]
    fn edge_sections_are_not_the_kernel_s_business() {
        assert!(Config::from_toml("[server]\ntitle = \"x\"\n").is_err());
        assert!(Config::from_toml("[providers.gatus]\nurl = \"http://g\"\n").is_err());
    }

    #[test]
    fn a_service_has_a_health_url() {
        let raw = "[[services]]\nid = \"films\"\nadapter = \"plex\"\nurl = \"http://m:32400\"\nhealth_path = \"/identity\"\n";
        let services = Config::from_toml(raw).unwrap().services;
        assert_eq!(
            services[0].health_url().as_deref(),
            Some("http://m:32400/identity")
        );
    }

    #[test]
    fn a_service_id_is_a_unique_slug() {
        let twice = "[[services]]\nid = \"a\"\nadapter = \"web\"\n[[services]]\nid = \"a\"\nadapter = \"web\"\n";
        assert!(Config::from_toml(twice).is_err());
        let shouting = "[[services]]\nid = \"My Plex\"\nadapter = \"plex\"\n";
        assert!(Config::from_toml(shouting).is_err());
    }

    #[test]
    fn options_are_typed_when_read() {
        let raw = "[[services]]\nid = \"k\"\nadapter = \"kubernetes\"\n[services.options]\nlonghorn = \"yes\"\nextra = 1\n";
        let service = Config::from_toml(raw).unwrap().services.remove(0);
        assert!(service.boolean("longhorn").is_err());
        assert_eq!(service.boolean("missing"), Ok(None));
        assert_eq!(service.unknown_options(&["longhorn"]), vec!["extra"]);
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(Config::from_toml("[network]\nresolver = []\n").is_err());
    }

    #[test]
    fn urls_need_a_scheme() {
        let error = Config::from_toml("[[apps]]\nname = \"x\"\nurl = \"x.example.com\"\n")
            .expect_err("missing scheme");
        assert!(error.to_string().contains("apps.url"));
    }

    #[test]
    fn resolvers_are_ip_addresses_with_an_optional_port() {
        assert_eq!(resolver_address("192.0.2.1").unwrap().port(), 53);
        assert_eq!(resolver_address("192.0.2.1:5353").unwrap().port(), 5353);
        assert!(resolver_address("dns.example.test").is_none());
        let raw = "[[network.resolvers]]\nname = \"Main\"\naddress = \"dns.example.test\"\n";
        assert!(Config::from_toml(raw).is_err());
    }

    #[test]
    fn an_agent_workload_is_namespace_and_name() {
        let ok = "[[agents]]\nname = \"A\"\nworkload = \"ai/assistant\"\n";
        assert!(Config::from_toml(ok).is_ok());
        let bad = "[[agents]]\nname = \"A\"\nworkload = \"assistant\"\n";
        assert!(Config::from_toml(bad).is_err());
    }

    #[test]
    fn restart_namespaces_must_be_namespace_names() {
        assert!(Config::from_toml("[actions]\nrestart_namespaces = [\"web-apps\"]\n").is_ok());
        for bad in ["", "Apps", "a/b", "a.b", "*"] {
            let raw = format!("[actions]\nrestart_namespaces = [\"{bad}\"]\n");
            assert!(Config::from_toml(&raw).is_err(), "{bad}");
        }
        assert!(Config::from_toml("[actions]\nrestart = true\n").is_err());
        // The pool is off unless switched on, and its rules are checked.
        assert!(!Config::default().pool.enabled);
        let pool = Config::from_toml(
            "[pool]\nenabled = true\n[pool.profiles.builds]\ncommands = [\"cargo\"]\n",
        )
        .unwrap();
        assert!(pool.pool.enabled && pool.pool.profiles.contains_key("builds"));
        assert!(Config::from_toml("[pool.timing]\nlease_seconds = 1\n").is_err());
        assert!(Config::from_toml(
            "[pool.profiles.x]\nmachine_labels = { \"self.zone\" = \"a\" }\n"
        )
        .is_err());
        assert!(Config::from_toml("[pool]\nenable = true\n").is_err());
    }

    #[test]
    fn new_sections_are_off_and_empty_by_default() {
        let config = Config::from_toml("").unwrap();
        assert!(config.sections.is_empty());
        assert!(!config.app_platform.enabled && config.app_platform.allowed_hosts.is_empty());
        assert_eq!(config.events.retention, 10_000);
        assert_eq!(config.events.confirm, 2);
    }

    #[test]
    fn sections_apps_and_events_are_checked() {
        let section = "[[sections]]\nid = \"finance\"\nicon = \"wallet\"\norder = 35\nnames = { en = \"Finance\", es = \"Finanzas\", pt = \"Finanças\" }\n";
        assert_eq!(Config::from_toml(section).unwrap().sections.len(), 1);
        let twice = format!("{section}{section}");
        let error = Config::from_toml(&twice).unwrap_err().to_string();
        assert!(error.contains("sections[1].id"), "{error}");
        let builtin = section.replace("finance", "vault");
        assert!(Config::from_toml(&builtin).is_err());
        assert!(Config::from_toml("[events]\nretention = 5\n").is_err());
        assert!(Config::from_toml("[events]\nconfirm = 0\n").is_err());
        for bad in ["http://192.0.2.1", "192.0.2.1/x", "", "a b"] {
            let text = format!("[app_platform]\nallowed_hosts = [{bad:?}]\n");
            let error = Config::from_toml(&text).unwrap_err().to_string();
            assert!(
                error.contains("app_platform.allowed_hosts[0]"),
                "{bad}: {error}"
            );
        }
        let hosts =
            Config::from_toml("[app_platform]\nallowed_hosts = [\"Finance.Example.com\"]\n")
                .unwrap();
        assert!(hosts.app_platform.allows_host("finance.example.com"));
        assert!(Config::from_toml("[app_platform]\nroot = true\n").is_err());
    }

    #[test]
    fn access_rules_are_read_and_checked() {
        assert!(Config::from_toml("").unwrap().access.is_empty());
        let raw = "[[services]]\nid = \"films\"\nadapter = \"web\"\n\
                   [[apps]]\nname = \"My Wiki\"\nurl = \"https://wiki.example.org\"\n\
                   [access.services.films]\nhousehold = \"read\"\n\
                   people = { ana = { may = \"operate\", only = [\"media\"] } }\n\
                   [access.services.flims]\n[access.links.my-wiki]\n[access.links.wiki]\n";
        let config = Config::from_toml(raw).unwrap();
        assert!(config.access.services["films"].of("bo").is_some());
        assert_eq!(
            config.access.unmatched(&config.services, &config.apps),
            ["access.services.flims", "access.links.wiki"]
        );
        for (bad, key) in [
            ("[access.services.films]\nagent = true\n", "agent"),
            ("[access.service.films]\n", "service"),
            (
                "[access.services.films.people]\nana = { may = \"read\", but = 1 }\n",
                "but",
            ),
            (
                "[access.services.films.people]\nana = \"admin\"\n",
                "none, discover, open, read or operate",
            ),
            (
                "[access.services.films]\nhousehold = { may = \"read\", only = [\"x\"] }\n",
                "access.services.films.household.only",
            ),
        ] {
            let error = Config::from_toml(bad).unwrap_err().to_string();
            assert!(error.contains(key), "{bad}: {error}");
        }
    }

    #[test]
    fn networking_entries_are_checked() {
        let ok = "[networking]\n\
                  [[networking.ports]]\nname = \"NAS SMB\"\nhost = \"192.0.2.20\"\nport = 445\n\
                  [[networking.health]]\nname = \"Gateway\"\nurl = \"http://192.0.2.1/\"\n\
                  [[networking.health]]\nname = \"API\"\nhost = \"192.0.2.100\"\nport = 6443\n";
        let config = Config::from_toml(ok).unwrap();
        assert_eq!(config.networking.ports.len(), 1);
        assert_eq!(config.networking.health.len(), 2);
        let duplicate = "[[networking.ports]]\nname = \"A\"\nhost = \"192.0.2.1\"\nport = 80\n\
                         [[networking.ports]]\nname = \"A\"\nhost = \"192.0.2.2\"\nport = 81\n";
        assert!(Config::from_toml(duplicate)
            .unwrap_err()
            .to_string()
            .contains("used more than once"));
        for bad in [
            "[[networking.ports]]\nname = \"A\"\nhost = \"192.0.2.1/x\"\nport = 80\n",
            "[[networking.ports]]\nname = \"A\"\nhost = \"192.0.2.1\"\nport = 0\n",
            "[[networking.health]]\nname = \"A\"\nurl = \"ftp://192.0.2.1/\"\n",
            "[[networking.health]]\nname = \"A\"\nurl = \"http://user:secret@example.org/\"\n",
            "[[networking.health]]\nname = \"A\"\nurl = \"http://example.org/#private\"\n",
            "[[networking.health]]\nname = \"A\"\nurl = \"http:///path\"\n",
            "[[networking.health]]\nname = \"A\"\n",
            "[[networking.health]]\nname = \"A\"\nurl = \"http://192.0.2.1/\"\nport = 80\n",
        ] {
            assert!(Config::from_toml(bad).is_err(), "{bad}");
        }
        let speed_ok = "[networking.speedtest]\nenabled = true\ninterval_minutes = 30\n\
                        download_url = \"http://192.0.2.1/down\"\nupload_url = \"http://192.0.2.1/up\"\n";
        assert!(Config::from_toml(speed_ok).is_ok());
        for bad in [
            "[networking.speedtest]\nenabled = true\n",
            "[networking.speedtest]\nenabled = true\ndownload_url = \"http://192.0.2.1/down\"\n",
            "[networking.speedtest]\ninterval_minutes = 0\n",
            "[networking.speedtest]\ntimeout_seconds = 1\n",
            "[networking.speedtest]\nretention = 0\n",
            "[networking.speedtest]\nupload_url = \"ftp://192.0.2.1/up\"\n",
            "[networking.speedtest]\nupload_url = \"https://user:secret@example.org/up\"\n",
        ] {
            assert!(Config::from_toml(bad).is_err(), "{bad}");
        }
    }
}
