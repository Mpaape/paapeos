//! The whole configuration file, split between the layers that read it.
//!
//! The kernel reads its own part ([`Config`]); the web interface reads
//! `[server]` and `[auth]`, the adapters read `[http]`, the state store
//! reads `[state]`, and the deprecated `[providers]`
//! section is migrated into `[[services]]` here, before the kernel sees it.
//! The file format is unchanged: the same keys work as before.
//!
//! Rules that span sections are checked here too: the machine pool
//! (`[pool] enabled = true`) runs commands on machines, so it refuses to
//! start without sign-in (`[auth] mode = "token"`).

use paapeos_core::config::{Config, ConfigError};
use paapeos_providers::http::HttpSettings;
use paapeos_providers::legacy::LegacyProviders;
use paapeos_store::StateSettings;
use paapeos_web::auth::{AuthMode, AuthSettings};
use paapeos_web::ServerSettings;
use serde::de::DeserializeOwned;

/// Everything the configuration file says, sorted by who needs it.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The kernel's part, with the services of `[providers]` already in it.
    pub config: Config,
    /// `[server]`: how the web interface listens and looks.
    pub server: ServerSettings,
    /// `[http]`: how the adapters reach the services.
    pub http: HttpSettings,
    /// `[auth]`: API tokens and who may read without one.
    pub auth: AuthSettings,
    /// `[state]`: where paapeOS keeps its audit log and health history.
    pub state: StateSettings,
    /// Whether the file still uses the deprecated `[providers]` section.
    pub uses_legacy_providers: bool,
}

impl Settings {
    /// Parses and checks a configuration file.
    pub fn from_toml(raw: &str) -> Result<Settings, ConfigError> {
        let mut table: toml::Table =
            toml::from_str(raw).map_err(|error| ConfigError::Parse(error.to_string()))?;
        let server: ServerSettings = section(&mut table, "server")?;
        let http: HttpSettings = section(&mut table, "http")?;
        let auth: AuthSettings = section(&mut table, "auth")?;
        let state: StateSettings = section(&mut table, "state")?;
        let legacy: LegacyProviders = section(&mut table, "providers")?;
        legacy.validate()?;
        let mut config = Config::from_table(table)?;
        let migrated = legacy.services();
        let uses_legacy_providers = !migrated.is_empty();
        if uses_legacy_providers {
            config.services.splice(0..0, migrated);
            config.validate()?;
        }
        if config.pool.enabled && auth.mode == AuthMode::Open {
            return Err(ConfigError::Invalid(
                "[pool] enabled = true needs [auth] mode = \"token\": submitting a task runs a \
                 command on a machine, which must never be open to anyone who reaches the server"
                    .to_string(),
            ));
        }
        Ok(Settings {
            config,
            server,
            http,
            auth,
            state,
            uses_legacy_providers,
        })
    }
}

/// Takes one top-level section out of the file, or its default when absent.
fn section<T: DeserializeOwned + Default>(
    table: &mut toml::Table,
    key: &str,
) -> Result<T, ConfigError> {
    match table.remove(key) {
        None => Ok(T::default()),
        Some(value) => value
            .try_into()
            .map_err(|error: toml::de::Error| ConfigError::Parse(format!("[{key}]: {error}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::i18n::Lang;

    #[test]
    fn empty_file_is_a_valid_configuration() {
        let settings = Settings::from_toml("").expect("empty config");
        assert_eq!(settings.server.listen, "0.0.0.0:8080");
        assert_eq!(settings.http.timeout_seconds, 5);
        assert!(settings.config.services.is_empty());
        assert!(!settings.uses_legacy_providers);
    }

    #[test]
    fn the_example_files_parse() {
        let example = include_str!("../../../config.example.toml");
        let settings = Settings::from_toml(example).expect("config.example.toml must stay valid");
        assert!(
            !settings.uses_legacy_providers,
            "the example uses [[services]]"
        );
        assert!(!settings.config.services.is_empty());
        assert!(!settings.config.apps.is_empty());
        assert!(!settings.config.agents.is_empty());
        assert!(!settings.config.network.resolvers.is_empty());
        assert!(
            !settings.config.pool.enabled,
            "the example runs in open mode"
        );
        assert!(settings.config.pool.profile("builds").is_ok());
        let deploy = include_str!("../../../deploy/kubernetes/config.toml");
        Settings::from_toml(deploy).expect("deploy/kubernetes/config.toml must stay valid");
    }

    #[test]
    fn the_older_providers_form_becomes_services_first() {
        let raw = "[providers.prometheus]\nurl = \"http://p:9090\"\n\
                   [[services]]\nid = \"films\"\nadapter = \"plex\"\nurl = \"http://m:32400\"\n";
        let settings = Settings::from_toml(raw).unwrap();
        assert!(settings.uses_legacy_providers);
        let ids: Vec<&str> = settings
            .config
            .services
            .iter()
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(ids, vec!["prometheus", "films"]);
    }

    #[test]
    fn a_service_id_clashing_with_an_older_block_is_refused() {
        let clash = "[providers.gatus]\nurl = \"http://g\"\n[[services]]\nid = \"gatus\"\nadapter = \"web\"\n";
        assert!(Settings::from_toml(clash).is_err());
    }

    #[test]
    fn edge_sections_are_read_with_the_same_keys() {
        let raw = "[server]\nlisten = \"127.0.0.1:9000\"\ntitle = \"Lab\"\ndefault_lang = \"pt-BR\"\nrefresh_seconds = 0\n\
                   [http]\ntimeout_seconds = 9\nextra_ca_files = [\"/etc/ca.pem\"]\n";
        let settings = Settings::from_toml(raw).unwrap();
        assert_eq!(settings.server.listen, "127.0.0.1:9000");
        assert_eq!(settings.server.default_lang, Lang::Pt);
        assert_eq!(settings.http.timeout_seconds, 9);
        assert_eq!(settings.http.extra_ca_files.len(), 1);
    }

    #[test]
    fn auth_and_state_are_read() {
        let raw = "[auth]\nmode = \"token\"\n[[auth.tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08\"\n\
                   [state]\npath = \"/var/lib/paapeos/state.redb\"\nhistory_days = 3\n\
                   [actions]\nrestart_namespaces = [\"apps\"]\n";
        let settings = Settings::from_toml(raw).unwrap();
        assert_eq!(settings.auth.tokens.len(), 1);
        assert_eq!(settings.state.history_days, 3);
        assert!(settings.config.actions.may_restart_in("apps"));
        let defaults = Settings::from_toml("").unwrap();
        assert_eq!(defaults.auth.mode, paapeos_web::auth::AuthMode::Open);
        assert_eq!(defaults.state.path, None);
        assert!(Settings::from_toml("[auth]\nmode = \"closed\"\n").is_err());
        assert!(Settings::from_toml("[state]\nfile = \"x\"\n").is_err());
    }

    #[test]
    fn the_pool_is_off_unless_asked_for_and_never_in_open_mode() {
        let defaults = Settings::from_toml("").unwrap();
        assert!(!defaults.config.pool.enabled);
        let open = Settings::from_toml("[pool]\nenabled = true\n").expect_err("open mode");
        assert!(
            open.to_string().contains("[auth] mode = \"token\""),
            "{open}"
        );
        let token = "[auth]\nmode = \"token\"\n[[auth.tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08\"\n";
        let on = Settings::from_toml(&format!(
            "{token}[pool]\nenabled = true\nenrolment_ttl_seconds = 600\n\
             [pool.timing]\nheartbeat_seconds = 5\n\
             [pool.profiles.build]\ncommands = [\"cargo\"]\n"
        ))
        .unwrap();
        assert!(on.config.pool.enabled);
        assert_eq!(on.config.pool.enrolment_ttl_seconds, 600);
        assert_eq!(on.config.pool.timing.heartbeat_seconds, 5);
        assert!(on.config.pool.profile("build").is_ok());
        // The pool's own rules are checked too.
        assert!(
            Settings::from_toml(&format!("{token}[pool]\nenrolment_ttl_seconds = 1\n")).is_err()
        );
        assert!(Settings::from_toml("[pool]\nnodes = 3\n").is_err());
    }

    #[test]
    fn mistakes_are_refused() {
        assert!(Settings::from_toml("[server]\nlisten_on = \"x\"\n").is_err());
        assert!(Settings::from_toml("[server]\ndefault_lang = \"de\"\n").is_err());
        assert!(Settings::from_toml("[http]\ntimeout = 1\n").is_err());
        assert!(Settings::from_toml("[providers.teapot]\nurl = \"http://t\"\n").is_err());
        assert!(Settings::from_toml("[unknown]\n").is_err());
        let error = Settings::from_toml("[providers.prometheus]\nurl = \"prometheus:9090\"\n")
            .expect_err("missing scheme");
        assert!(error.to_string().contains("providers.prometheus.url"));
    }
}
