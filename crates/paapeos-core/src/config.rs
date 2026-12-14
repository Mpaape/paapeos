//! The configuration file. Everything environment-specific lives here, so the
//! same binary runs on any homelab.

use crate::i18n::Lang;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("invalid configuration: {0}")]
    Parse(String),
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub server: Server,
    #[serde(default)]
    pub http: Http,
    #[serde(default)]
    pub providers: Providers,
    #[serde(default)]
    pub services: Vec<ServiceEntry>,
    #[serde(default)]
    pub apps: Vec<AppEntry>,
    #[serde(default)]
    pub agents: Vec<AgentEntry>,
    /// The machines and devices of the installation, as the owner describes them.
    #[serde(default)]
    pub inventory: Vec<HostEntry>,
    #[serde(default)]
    pub network: Network,
    #[serde(default)]
    pub context: Context,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Server {
    pub listen: String,
    pub title: String,
    /// Language used when the browser asks for none of the supported ones.
    pub default_lang: String,
    /// Seconds between automatic page refreshes. 0 turns it off.
    pub refresh_seconds: u64,
}

impl Default for Server {
    fn default() -> Self {
        Server {
            listen: "0.0.0.0:8080".to_string(),
            title: "paapeOS".to_string(),
            default_lang: "en".to_string(),
            refresh_seconds: 30,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Http {
    /// Time limit for each request to a provider.
    pub timeout_seconds: u64,
    /// Extra certificate authorities (PEM) to trust, e.g. an internal CA.
    pub extra_ca_files: Vec<PathBuf>,
}

impl Default for Http {
    fn default() -> Self {
        Http {
            timeout_seconds: 5,
            extra_ca_files: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Providers {
    pub prometheus: Option<Endpoint>,
    pub alertmanager: Option<Alertmanager>,
    pub gatus: Option<Endpoint>,
    pub kubernetes: Option<Kubernetes>,
    pub vaultwarden: Option<Endpoint>,
    pub openai: Option<OpenAi>,
    pub huggingface: Option<HuggingFace>,
    pub forgejo: Option<CodeHost>,
    pub plex: Option<Plex>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alertmanager {
    pub url: String,
    /// Label matchers, e.g. `severity="critical"`. Only matching alerts are shown.
    #[serde(default)]
    pub filter: Vec<String>,
    /// Alert names that are never shown.
    #[serde(default = "default_ignored_alerts")]
    pub ignore: Vec<String>,
}

fn default_ignored_alerts() -> Vec<String> {
    vec!["Watchdog".to_string(), "InfoInhibitor".to_string()]
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kubernetes {
    /// API server URL. Defaults to the in-cluster address.
    pub url: Option<String>,
    /// Defaults to the service account token mounted in the pod.
    pub token_file: Option<PathBuf>,
    /// Defaults to the cluster CA mounted in the pod.
    pub ca_file: Option<PathBuf>,
    /// List Ingress hosts as apps.
    #[serde(default = "yes")]
    pub discover_ingresses: bool,
    /// Read Longhorn volumes for the storage module.
    #[serde(default)]
    pub longhorn: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenAi {
    /// Base URL of an OpenAI-compatible server (Ollama, llama.cpp, vLLM, mistral.rs...).
    pub url: String,
    pub name: Option<String>,
    pub api_key_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HuggingFace {
    /// Hugging Face user or organization whose public models are listed.
    pub user: String,
}

/// A Forgejo or Gitea server.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeHost {
    pub url: String,
    pub name: Option<String>,
    /// File holding an access token with read scope. Without it only public repositories are listed.
    pub token_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plex {
    pub url: String,
    pub name: Option<String>,
    /// File holding the Plex token. paapeOS only reads libraries and sessions with it.
    pub token_file: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppEntry {
    pub name: String,
    pub url: String,
    #[serde(default = "default_category")]
    pub category: String,
}

fn default_category() -> String {
    "apps".to_string()
}

/// One service of the homelab: what it is, where it answers and which adapter
/// talks to it. See `docs/services.md`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceEntry {
    /// Short, unique, lowercase: it names the service in the API.
    pub id: String,
    /// The kind of service. `paaped --adapters` lists the ones available.
    pub adapter: String,
    pub name: Option<String>,
    pub url: Option<String>,
    /// File holding the token or key the adapter needs, when it needs one.
    pub token_file: Option<PathBuf>,
    /// Where it runs, in your own words.
    pub runs_on: Option<String>,
    /// When set, the service is also listed among the apps, in this category.
    pub category: Option<String>,
    /// Path asked to learn whether the service answers. Defaults to `url` itself.
    pub health_path: Option<String>,
    /// Settings only this adapter understands.
    #[serde(default)]
    pub options: toml::Table,
}

impl ServiceEntry {
    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id)
    }

    /// The address asked to learn whether the service answers.
    pub fn health_url(&self) -> Option<String> {
        let url = self.url.as_deref()?;
        Some(match &self.health_path {
            Some(path) => format!("{}{path}", url.trim_end_matches('/')),
            None => url.to_string(),
        })
    }

    pub fn string(&self, key: &str) -> Result<Option<String>, String> {
        match self.options.get(key) {
            None => Ok(None),
            Some(toml::Value::String(text)) => Ok(Some(text.clone())),
            Some(_) => Err(self.wrong(key, "a string")),
        }
    }

    pub fn boolean(&self, key: &str) -> Result<Option<bool>, String> {
        match self.options.get(key) {
            None => Ok(None),
            Some(toml::Value::Boolean(value)) => Ok(Some(*value)),
            Some(_) => Err(self.wrong(key, "true or false")),
        }
    }

    pub fn strings(&self, key: &str) -> Result<Option<Vec<String>>, String> {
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

    /// The option keys the adapter does not know.
    pub fn unknown_options(&self, known: &[&str]) -> Vec<String> {
        self.options
            .keys()
            .filter(|key| !known.contains(&key.as_str()))
            .cloned()
            .collect()
    }

    fn wrong(&self, key: &str, expected: &str) -> String {
        format!("options.{key} must be {expected}")
    }
}

fn strings_value(items: &[String]) -> toml::Value {
    toml::Value::Array(items.iter().cloned().map(toml::Value::String).collect())
}

/// What `/api/v1/context` adds to the live state.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    /// A Markdown file with what an agent cannot find out by itself: house
    /// rules, how to get access, known limits. Read on every request.
    pub notes_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentEntry {
    pub name: String,
    /// What the agent is for, in your own words.
    #[serde(default)]
    pub role: String,
    pub url: Option<String>,
    /// `namespace/name` of the cluster workload that runs the agent.
    pub workload: Option<String>,
}

/// One machine or device. Only the name is required; everything else is what
/// the owner knows about it. Served as-is at `/api/v1/inventory`, so agents
/// can look a machine up instead of being told about it.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HostEntry {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// What it is for: "cluster node", "NAS", "router"...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware: Option<String>,
    /// How to reach it: "ssh by key as root", "web UI only"... Never a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<String>,
    /// What runs on it, in the owner's words.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Network {
    /// DNS servers to compare.
    pub resolvers: Vec<ResolverEntry>,
    /// Names to resolve besides the hosts of the apps.
    pub names: Vec<String>,
    /// Resolve the host of every app on every DNS server.
    pub check_app_hosts: bool,
}

impl Default for Network {
    fn default() -> Self {
        Network {
            resolvers: Vec::new(),
            names: Vec::new(),
            check_app_hosts: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolverEntry {
    pub name: String,
    /// IP address of the DNS server, optionally with a port (default 53).
    pub address: String,
}

/// Parses `192.0.2.1`, `192.0.2.1:5353` or `[2001:db8::1]:53`.
pub fn resolver_address(address: &str) -> Option<SocketAddr> {
    address.parse::<SocketAddr>().ok().or_else(|| {
        address
            .parse::<IpAddr>()
            .ok()
            .map(|ip| SocketAddr::new(ip, 53))
    })
}

impl Config {
    pub fn from_toml(raw: &str) -> Result<Config, ConfigError> {
        let config: Config =
            toml::from_str(raw).map_err(|error| ConfigError::Parse(error.to_string()))?;
        config.validate()?;
        Ok(config)
    }

    /// Every service: the ones under `[providers]` (the older, one-of-each
    /// form) followed by the `[[services]]` list.
    pub fn all_services(&self) -> Vec<ServiceEntry> {
        let p = &self.providers;
        let mut services = Vec::new();
        let simple = |id: &str, adapter: &str, url: &str| ServiceEntry {
            id: id.to_string(),
            adapter: adapter.to_string(),
            url: Some(url.to_string()),
            ..ServiceEntry::default()
        };
        if let Some(prometheus) = &p.prometheus {
            services.push(simple("prometheus", "prometheus", &prometheus.url));
        }
        if let Some(alertmanager) = &p.alertmanager {
            let mut entry = simple("alertmanager", "alertmanager", &alertmanager.url);
            entry
                .options
                .insert("filter".to_string(), strings_value(&alertmanager.filter));
            entry
                .options
                .insert("ignore".to_string(), strings_value(&alertmanager.ignore));
            services.push(entry);
        }
        if let Some(gatus) = &p.gatus {
            services.push(simple("gatus", "gatus", &gatus.url));
        }
        if let Some(cluster) = &p.kubernetes {
            let mut entry = ServiceEntry {
                id: "kubernetes".to_string(),
                adapter: "kubernetes".to_string(),
                url: cluster.url.clone(),
                token_file: cluster.token_file.clone(),
                ..ServiceEntry::default()
            };
            if let Some(path) = &cluster.ca_file {
                entry.options.insert(
                    "ca_file".to_string(),
                    toml::Value::String(path.display().to_string()),
                );
            }
            entry.options.insert(
                "discover_ingresses".to_string(),
                toml::Value::Boolean(cluster.discover_ingresses),
            );
            entry.options.insert(
                "longhorn".to_string(),
                toml::Value::Boolean(cluster.longhorn),
            );
            services.push(entry);
        }
        if let Some(vault) = &p.vaultwarden {
            services.push(simple("vaultwarden", "vaultwarden", &vault.url));
        }
        if let Some(server) = &p.openai {
            let mut entry = simple("openai", "openai", &server.url);
            entry.name = server.name.clone();
            entry.token_file = server.api_key_file.clone();
            services.push(entry);
        }
        if let Some(hub) = &p.huggingface {
            let mut entry = ServiceEntry {
                id: "huggingface".to_string(),
                adapter: "hf-hub".to_string(),
                ..ServiceEntry::default()
            };
            entry
                .options
                .insert("author".to_string(), toml::Value::String(hub.user.clone()));
            services.push(entry);
        }
        if let Some(host) = &p.forgejo {
            let mut entry = simple("forgejo", "forgejo", &host.url);
            entry.name = host.name.clone();
            entry.token_file = host.token_file.clone();
            services.push(entry);
        }
        if let Some(plex) = &p.plex {
            let mut entry = simple("plex", "plex", &plex.url);
            entry.name = plex.name.clone();
            entry.token_file = Some(plex.token_file.clone());
            services.push(entry);
        }
        services.extend(self.services.iter().cloned());
        services
    }

    pub fn default_lang(&self) -> Lang {
        Lang::parse(&self.server.default_lang).unwrap_or(Lang::En)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if Lang::parse(&self.server.default_lang).is_none() {
            return Err(ConfigError::Invalid(format!(
                "server.default_lang \"{}\" is not one of en, es, pt",
                self.server.default_lang
            )));
        }
        let providers = &self.providers;
        let mut urls: Vec<(&str, &str)> = Vec::new();
        if let Some(p) = &providers.prometheus {
            urls.push(("providers.prometheus.url", p.url.as_str()));
        }
        if let Some(p) = &providers.alertmanager {
            urls.push(("providers.alertmanager.url", p.url.as_str()));
        }
        if let Some(p) = &providers.gatus {
            urls.push(("providers.gatus.url", p.url.as_str()));
        }
        if let Some(url) = providers.kubernetes.as_ref().and_then(|k| k.url.as_ref()) {
            urls.push(("providers.kubernetes.url", url.as_str()));
        }
        if let Some(p) = &providers.vaultwarden {
            urls.push(("providers.vaultwarden.url", p.url.as_str()));
        }
        if let Some(p) = &providers.openai {
            urls.push(("providers.openai.url", p.url.as_str()));
        }
        if let Some(p) = &providers.forgejo {
            urls.push(("providers.forgejo.url", p.url.as_str()));
        }
        if let Some(p) = &providers.plex {
            urls.push(("providers.plex.url", p.url.as_str()));
        }
        for app in &self.apps {
            urls.push(("apps.url", app.url.as_str()));
        }
        for service in &self.services {
            if let Some(url) = &service.url {
                urls.push(("services.url", url.as_str()));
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
        let mut ids: Vec<String> = self.all_services().into_iter().map(|s| s.id).collect();
        ids.sort_unstable();
        if let Some(pair) = ids.windows(2).find(|pair| pair[0] == pair[1]) {
            return Err(ConfigError::Invalid(format!(
                "services.id \"{}\" is used more than once",
                pair[0]
            )));
        }
        for agent in &self.agents {
            if let Some(url) = &agent.url {
                urls.push(("agents.url", url.as_str()));
            }
        }
        for (key, url) in urls {
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err(ConfigError::Invalid(format!(
                    "{key} \"{url}\" must start with http:// or https://"
                )));
            }
        }
        for agent in &self.agents {
            if let Some(workload) = &agent.workload {
                let valid = matches!(
                    workload.split_once('/'),
                    Some((namespace, name))
                        if !namespace.is_empty() && !name.is_empty() && !name.contains('/')
                );
                if !valid {
                    return Err(ConfigError::Invalid(format!(
                        "agents.workload \"{workload}\" must be namespace/name"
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
        if let Some(hf) = &providers.huggingface {
            let valid = !hf.user.is_empty()
                && hf
                    .user
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
            if !valid {
                return Err(ConfigError::Invalid(
                    "providers.huggingface.user is not a valid Hugging Face name".to_string(),
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_is_a_valid_configuration() {
        let config = Config::from_toml("").expect("empty config");
        assert_eq!(config.server.listen, "0.0.0.0:8080");
        assert!(config.providers.prometheus.is_none());
        assert!(config.apps.is_empty());
    }

    #[test]
    fn the_example_file_parses() {
        let raw = include_str!("../../../config.example.toml");
        let config = Config::from_toml(raw).expect("config.example.toml must stay valid");
        assert!(config.providers.prometheus.is_some());
        assert!(!config.apps.is_empty());
        assert!(!config.agents.is_empty());
        assert!(!config.network.resolvers.is_empty());
    }

    #[test]
    fn the_older_providers_form_becomes_services() {
        let raw = "[providers.prometheus]\nurl = \"http://p:9090\"\n\
                   [providers.alertmanager]\nurl = \"http://a:9093\"\nfilter = [\"x=\\\"y\\\"\"]\n\
                   [[services]]\nid = \"films\"\nadapter = \"plex\"\nurl = \"http://m:32400\"\nhealth_path = \"/identity\"\n";
        let services = Config::from_toml(raw).unwrap().all_services();
        let ids: Vec<&str> = services.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["prometheus", "alertmanager", "films"]);
        assert_eq!(
            services[1].strings("filter").unwrap(),
            Some(vec!["x=\"y\"".to_string()])
        );
        assert_eq!(
            services[2].health_url().as_deref(),
            Some("http://m:32400/identity")
        );
    }

    #[test]
    fn a_service_id_is_a_unique_slug() {
        let twice = "[[services]]\nid = \"a\"\nadapter = \"web\"\n[[services]]\nid = \"a\"\nadapter = \"web\"\n";
        assert!(Config::from_toml(twice).is_err());
        let clash = "[providers.gatus]\nurl = \"http://g\"\n[[services]]\nid = \"gatus\"\nadapter = \"web\"\n";
        assert!(Config::from_toml(clash).is_err());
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
        assert!(Config::from_toml("[server]\nlisten_on = \"x\"\n").is_err());
    }

    #[test]
    fn urls_need_a_scheme() {
        let error = Config::from_toml("[providers.prometheus]\nurl = \"prometheus:9090\"\n")
            .expect_err("missing scheme");
        assert!(error.to_string().contains("providers.prometheus.url"));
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
    fn unsupported_language_is_rejected() {
        assert!(Config::from_toml("[server]\ndefault_lang = \"de\"\n").is_err());
    }

    #[test]
    fn alertmanager_ignores_watchdog_by_default() {
        let config =
            Config::from_toml("[providers.alertmanager]\nurl = \"http://am:9093\"\n").unwrap();
        let ignore = config.providers.alertmanager.unwrap().ignore;
        assert!(ignore.iter().any(|name| name == "Watchdog"));
    }
}
