//! The older `[providers]` section of the configuration file, kept as a
//! migration.
//!
//! Before the service registry, each product had its own fixed block
//! (`[providers.prometheus]`, `[providers.plex]`...). The kernel no longer
//! knows product names: this module reads those blocks and turns each one
//! into the generic [`ServiceEntry`] the registry builds. It is deprecated;
//! [`DEPRECATION`] tells the owner how to move to `[[services]]`.

use paapeos_core::config::{is_http_url, ConfigError, ServiceEntry};
use serde::Deserialize;
use std::path::PathBuf;

/// What the composition root logs when a file still uses `[providers]`.
pub const DEPRECATION: &str = "the [providers] section is deprecated and will be removed in a \
     future release; declare each service as a [[services]] block instead (see \
     config.example.toml and docs/how-to/add-a-service.md)";

/// The `[providers]` section: one optional block per product.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyProviders {
    /// `[providers.prometheus]`: becomes a `prometheus` service.
    pub prometheus: Option<Endpoint>,
    /// `[providers.alertmanager]`: becomes an `alertmanager` service.
    pub alertmanager: Option<Alertmanager>,
    /// `[providers.gatus]`: becomes a `gatus` service.
    pub gatus: Option<Endpoint>,
    /// `[providers.kubernetes]`: becomes a `kubernetes` service.
    pub kubernetes: Option<Kubernetes>,
    /// `[providers.vaultwarden]`: becomes a `vaultwarden` service.
    pub vaultwarden: Option<Endpoint>,
    /// `[providers.openai]`: becomes an `openai` service.
    pub openai: Option<OpenAi>,
    /// `[providers.huggingface]`: becomes an `hf-hub` service.
    pub huggingface: Option<HuggingFace>,
    /// `[providers.forgejo]`: becomes a `forgejo` service.
    pub forgejo: Option<CodeHost>,
    /// `[providers.plex]`: becomes a `plex` service.
    pub plex: Option<Plex>,
}

/// A block that only has an address.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    /// Base address of the service (`http://` or `https://`).
    pub url: String,
}

/// `[providers.alertmanager]`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alertmanager {
    /// Base address of the Alertmanager.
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

/// `[providers.kubernetes]`. Every key is optional inside a cluster.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kubernetes {
    /// API server address; the in-cluster address when `None`.
    pub url: Option<String>,
    /// Service account token; the pod's own when `None`.
    pub token_file: Option<PathBuf>,
    /// Certificate authority of the API server.
    pub ca_file: Option<PathBuf>,
    /// List Ingress hosts as apps (default `true`).
    #[serde(default = "yes")]
    pub discover_ingresses: bool,
    /// Read Longhorn volumes for the storage module (default `false`).
    #[serde(default)]
    pub longhorn: bool,
}

fn yes() -> bool {
    true
}

/// `[providers.openai]`: an OpenAI-compatible model server.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenAi {
    /// Base address of the server.
    pub url: String,
    /// Name shown on screen.
    pub name: Option<String>,
    /// File holding the API key, sent as a bearer token.
    pub api_key_file: Option<PathBuf>,
}

/// `[providers.huggingface]`: public models on the Hugging Face hub.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HuggingFace {
    /// User or organization whose public models are listed.
    pub user: String,
}

/// `[providers.forgejo]`: a Forgejo or Gitea server.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeHost {
    /// Base address of the server.
    pub url: String,
    /// Name shown on screen.
    pub name: Option<String>,
    /// File holding an access token.
    pub token_file: Option<PathBuf>,
}

/// `[providers.plex]`: a Plex Media Server.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plex {
    /// Base address of the server.
    pub url: String,
    /// Name shown on screen.
    pub name: Option<String>,
    /// File holding the `X-Plex-Token`.
    pub token_file: PathBuf,
}

fn strings_value(items: &[String]) -> toml::Value {
    toml::Value::Array(items.iter().cloned().map(toml::Value::String).collect())
}

impl LegacyProviders {
    /// Whether any block is present.
    pub fn is_empty(&self) -> bool {
        self.services().is_empty()
    }

    /// Checks what only this section can get wrong, naming the old keys.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Invalid`] when an address does not start with
    /// `http://` or `https://`, or the Hugging Face user is not a valid
    /// name.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let mut urls: Vec<(&str, &str)> = Vec::new();
        if let Some(p) = &self.prometheus {
            urls.push(("providers.prometheus.url", &p.url));
        }
        if let Some(p) = &self.alertmanager {
            urls.push(("providers.alertmanager.url", &p.url));
        }
        if let Some(p) = &self.gatus {
            urls.push(("providers.gatus.url", &p.url));
        }
        if let Some(url) = self.kubernetes.as_ref().and_then(|k| k.url.as_ref()) {
            urls.push(("providers.kubernetes.url", url));
        }
        if let Some(p) = &self.vaultwarden {
            urls.push(("providers.vaultwarden.url", &p.url));
        }
        if let Some(p) = &self.openai {
            urls.push(("providers.openai.url", &p.url));
        }
        if let Some(p) = &self.forgejo {
            urls.push(("providers.forgejo.url", &p.url));
        }
        if let Some(p) = &self.plex {
            urls.push(("providers.plex.url", &p.url));
        }
        for (key, url) in urls {
            if !is_http_url(url) {
                return Err(ConfigError::Invalid(format!(
                    "{key} \"{url}\" must start with http:// or https://"
                )));
            }
        }
        if let Some(hf) = &self.huggingface {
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

    /// Each block as the `[[services]]` entry it stands for, in a fixed order.
    pub fn services(&self) -> Vec<ServiceEntry> {
        let mut services = Vec::new();
        let simple = |id: &str, adapter: &str, url: &str| ServiceEntry {
            id: id.to_string(),
            adapter: adapter.to_string(),
            url: Some(url.to_string()),
            ..ServiceEntry::default()
        };
        if let Some(prometheus) = &self.prometheus {
            services.push(simple("prometheus", "prometheus", &prometheus.url));
        }
        if let Some(alertmanager) = &self.alertmanager {
            let mut entry = simple("alertmanager", "alertmanager", &alertmanager.url);
            entry
                .options
                .insert("filter".to_string(), strings_value(&alertmanager.filter));
            entry
                .options
                .insert("ignore".to_string(), strings_value(&alertmanager.ignore));
            services.push(entry);
        }
        if let Some(gatus) = &self.gatus {
            services.push(simple("gatus", "gatus", &gatus.url));
        }
        if let Some(cluster) = &self.kubernetes {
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
        if let Some(vault) = &self.vaultwarden {
            services.push(simple("vaultwarden", "vaultwarden", &vault.url));
        }
        if let Some(server) = &self.openai {
            let mut entry = simple("openai", "openai", &server.url);
            entry.name = server.name.clone();
            entry.token_file = server.api_key_file.clone();
            services.push(entry);
        }
        if let Some(hub) = &self.huggingface {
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
        if let Some(host) = &self.forgejo {
            let mut entry = simple("forgejo", "forgejo", &host.url);
            entry.name = host.name.clone();
            entry.token_file = host.token_file.clone();
            services.push(entry);
        }
        if let Some(plex) = &self.plex {
            let mut entry = simple("plex", "plex", &plex.url);
            entry.name = plex.name.clone();
            entry.token_file = Some(plex.token_file.clone());
            services.push(entry);
        }
        services
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::HttpSettings;
    use crate::registry;

    fn parse(raw: &str) -> LegacyProviders {
        toml::from_str(raw).expect("valid [providers] section")
    }

    #[test]
    fn each_block_becomes_a_service() {
        let legacy = parse(
            "[prometheus]\nurl = \"http://p:9090\"\n\
             [alertmanager]\nurl = \"http://a:9093\"\nfilter = [\"x=\\\"y\\\"\"]\n",
        );
        let services = legacy.services();
        let ids: Vec<&str> = services.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["prometheus", "alertmanager"]);
        assert_eq!(
            services[1].strings("filter").unwrap(),
            Some(vec!["x=\"y\"".to_string()])
        );
        assert!(services[1]
            .strings("ignore")
            .unwrap()
            .unwrap()
            .contains(&"Watchdog".to_string()));
    }

    #[test]
    fn the_migrated_services_still_build() {
        let legacy = parse("[gatus]\nurl = \"http://g\"\n[huggingface]\nuser = \"someone\"\n");
        let (providers, services) =
            registry::build(&legacy.services(), &HttpSettings::default()).expect("builds");
        assert_eq!(providers.checks.len(), 1);
        assert_eq!(providers.models.len(), 1);
        assert_eq!(services[1].adapter, "hf-hub");
    }

    #[test]
    fn old_keys_are_named_in_errors() {
        let error = parse("[prometheus]\nurl = \"prometheus:9090\"\n")
            .validate()
            .expect_err("missing scheme");
        assert!(error.to_string().contains("providers.prometheus.url"));
        assert!(parse("[huggingface]\nuser = \"a b\"\n").validate().is_err());
        assert!(parse("").is_empty());
    }
}
