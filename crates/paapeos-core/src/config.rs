//! The configuration file. Everything environment-specific lives here, so the
//! same binary runs on any homelab.

use crate::i18n::Lang;
use serde::Deserialize;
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
    pub apps: Vec<AppEntry>,
    #[serde(default)]
    pub agents: Vec<AgentEntry>,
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
