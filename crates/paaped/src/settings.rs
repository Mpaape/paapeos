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
//! start without sign-in (`[auth] mode = "token"`), and its cluster runner
//! (`[pool.kubernetes]`, read by the adapter) needs the pool on. And the
//! applications behind the reverse proxy (`[forward_auth]`) need sign-in, an
//! `https` address of this server and a trusted proxy.

use paapeos_core::config::{Config, ConfigError};
use paapeos_providers::http::HttpSettings;
use paapeos_providers::kubernetes_jobs::JobRunnerSettings;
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
    /// `[pool.kubernetes]`: whether the server runs the pool's attempts as
    /// Kubernetes Jobs, and how.
    pub pool_kubernetes: JobRunnerSettings,
    /// Whether the file still uses the deprecated `[providers]` section.
    pub uses_legacy_providers: bool,
    /// `[settings]`: what may be changed from paapeOS itself (ADR 30).
    pub policy: paapeos_core::settings::Policy,
    /// The people: the holders of `[[auth.tokens]]` and `[people]`
    /// (ADR 44).
    pub people: paapeos_core::roster::Roster,
}

impl Settings {
    /// Parses and checks a configuration file.
    #[cfg(test)]
    pub fn from_toml(raw: &str) -> Result<Settings, ConfigError> {
        let table: toml::Table =
            toml::from_str(raw).map_err(|error| ConfigError::Parse(error.to_string()))?;
        Settings::from_table(table)
    }

    /// Checks a parsed file, or the file with the settings changed from
    /// paapeOS over it (ADR 30): the same reading and the same rules.
    pub fn from_table(mut table: toml::Table) -> Result<Settings, ConfigError> {
        let people =
            paapeos_core::roster::Roster::from_table(&table).map_err(ConfigError::Invalid)?;
        table.remove("people");
        let policy: paapeos_core::settings::Policy = section(&mut table, "settings")?;
        policy.validate().map_err(ConfigError::Invalid)?;
        let server: ServerSettings = section(&mut table, "server")?;
        let http: HttpSettings = section(&mut table, "http")?;
        let auth: AuthSettings = section(&mut table, "auth")?;
        let state: StateSettings = section(&mut table, "state")?;
        let legacy: LegacyProviders = section(&mut table, "providers")?;
        legacy.validate()?;
        let pool_kubernetes = pool_kubernetes(&mut table)?;
        let mut config = Config::from_table(table)?;
        let migrated = legacy.services();
        let uses_legacy_providers = !migrated.is_empty();
        if uses_legacy_providers {
            config.services.splice(0..0, migrated);
            config.validate()?;
        }
        if config.pool.enabled && auth.mode == AuthMode::Open {
            return Err(ConfigError::Invalid(
                "[pool] enabled = true needs [auth] mode = \"token\" (or \"oidc\"): submitting a task runs a \
                 command on a machine, which must never be open to anyone who reaches the server"
                    .to_string(),
            ));
        }
        if pool_kubernetes.enabled && !config.pool.enabled {
            return Err(ConfigError::Invalid(
                "[pool.kubernetes] enabled = true needs [pool] enabled = true".to_string(),
            ));
        }
        if let Some(forward_auth) = &config.forward_auth {
            forward_auth
                .check(
                    &config,
                    &paapeos_core::forward_auth::Server {
                        open: auth.mode == AuthMode::Open,
                        public_url: server.public_url.as_deref(),
                        trusts_a_proxy: !server.trusted_proxies.is_empty(),
                    },
                )
                .map_err(ConfigError::Invalid)?;
        }
        if let Some(openid) = &config.openid_provider {
            let open = auth.mode == AuthMode::Open;
            openid
                .check(&config, open, server.public_url.as_deref())
                .map_err(ConfigError::Invalid)?;
        }
        Ok(Settings {
            config,
            server,
            http,
            auth,
            state,
            pool_kubernetes,
            uses_legacy_providers,
            policy,
            people,
        })
    }
}

/// Takes `[pool.kubernetes]` out of `[pool]`, which the kernel reads
/// without it, and checks it; the default when absent.
fn pool_kubernetes(table: &mut toml::Table) -> Result<JobRunnerSettings, ConfigError> {
    let value = match table.get_mut("pool") {
        Some(toml::Value::Table(pool)) => pool.remove("kubernetes"),
        _ => None,
    };
    let settings: JobRunnerSettings = match value {
        None => JobRunnerSettings::default(),
        Some(value) => value.try_into().map_err(|error: toml::de::Error| {
            ConfigError::Parse(format!("[pool.kubernetes]: {error}"))
        })?,
    };
    settings.validate().map_err(ConfigError::Invalid)?;
    Ok(settings)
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
        assert!(settings.config.actions.may_restart_in("cluster", "apps"));
        assert_eq!(settings.config.actions.deprecations().len(), 1);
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
    fn the_cluster_runner_is_off_unless_asked_for_and_needs_the_pool() {
        let defaults = Settings::from_toml("").unwrap();
        assert!(!defaults.pool_kubernetes.enabled);
        assert_eq!(defaults.pool_kubernetes.namespace, "paapeos-tasks");
        let token = "[auth]\nmode = \"token\"\n[[auth.tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08\"\n";
        let on = Settings::from_toml(&format!(
            "{token}[pool]\nenabled = true\n\
             [pool.kubernetes]\nenabled = true\nnamespace = \"lab-tasks\"\npending_seconds = 300\n\
             [[pool.kubernetes.tolerations]]\nkey = \"gpu\"\noperator = \"Exists\"\neffect = \"NoSchedule\"\n"
        ))
        .unwrap();
        assert!(on.config.pool.enabled);
        let runner = &on.pool_kubernetes;
        assert!(runner.enabled);
        assert_eq!(runner.namespace, "lab-tasks");
        assert_eq!(runner.pending_seconds, 300);
        assert_eq!(runner.tolerations[0].key.as_deref(), Some("gpu"));

        // Not without the pool, and never with a mistake.
        let alone = Settings::from_toml("[pool.kubernetes]\nenabled = true\n")
            .expect_err("the pool is off");
        assert!(
            alone.to_string().contains("[pool] enabled = true"),
            "{alone}"
        );
        assert!(Settings::from_toml("[pool.kubernetes]\nnamespace = \"Tasks!\"\n").is_err());
        assert!(Settings::from_toml("[pool.kubernetes]\nreplicas = 2\n").is_err());
        assert!(Settings::from_toml(
            "[[pool.kubernetes.tolerations]]\nkey = \"gpu\"\noperator = \"Maybe\"\n"
        )
        .is_err());
        // Off, it may still be described.
        let described =
            Settings::from_toml("[pool.kubernetes]\nnamespace = \"lab-tasks\"\n").unwrap();
        assert!(!described.pool_kubernetes.enabled);
        assert!(!described.config.pool.enabled);
    }

    #[test]
    fn the_commented_cluster_runner_of_the_example_is_valid() {
        let example = include_str!("../../../config.example.toml");
        let block: String = example
            .lines()
            .skip_while(|line| *line != "# [pool.kubernetes]")
            .take_while(|line| line.starts_with('#'))
            .map(|line| format!("{}\n", line.trim_start_matches('#').trim_start()))
            .collect();
        assert!(block.starts_with("[pool.kubernetes]"), "{block}");
        let token = "[auth]\nmode = \"token\"\n[[auth.tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08\"\n";
        let settings = Settings::from_toml(&format!("{token}[pool]\nenabled = true\n{block}"))
            .expect("the commented [pool.kubernetes] of config.example.toml must stay valid");
        assert!(settings.pool_kubernetes.enabled);
        assert_eq!(settings.pool_kubernetes.tolerations.len(), 1);
    }

    #[test]
    fn the_commented_apps_sections_and_events_of_the_example_are_valid() {
        let example = include_str!("../../../config.example.toml");
        let block: String = example
            .lines()
            .skip_while(|line| *line != "# [app_platform]")
            .take_while(|line| line.starts_with('#') || line.is_empty())
            .filter_map(|line| line.strip_prefix("# "))
            .take_while(|line| !line.starts_with("One document"))
            // Only what reads as TOML: a table, or a key and its value.
            .filter(|line| {
                line.starts_with('[')
                    || line.split_once(" = ").is_some_and(|(key, _)| {
                        key.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                    })
            })
            .map(|line| format!("{line}\n"))
            .collect();
        let settings =
            Settings::from_toml(&block).expect("the commented apps block must stay valid");
        assert!(settings.config.app_platform.enabled);
        assert_eq!(settings.config.sections.len(), 1);
        assert_eq!(settings.config.events.retention, 10_000);
    }

    #[test]
    fn forward_auth_is_refused_at_start_without_what_it_rests_on() {
        assert!(Settings::from_toml("")
            .unwrap()
            .config
            .forward_auth
            .is_none());
        let good = "[server]\npublic_url = \"https://paapeos.home.example.org\"\ntrusted_proxies = [\"192.0.2.1\"]\n\
                    [auth]\nmode = \"token\"\n[[auth.tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08\"\n\
                    [[services]]\nid = \"notes\"\nadapter = \"web\"\n\
                    [forward_auth.apps.notes]\nhost = \"notes.home.example.org\"\nservice = \"notes\"\n";
        let read = Settings::from_toml(good).unwrap().config.forward_auth;
        assert_eq!(read.unwrap().pass_hours, 12);
        for (from, to, named) in [
            ("mode = \"token\"", "mode = \"open\"", "auth.mode"),
            ("https://paapeos", "http://paapeos", "server.public_url"),
            ("\"192.0.2.1\"", "", "server.trusted_proxies"),
            (
                "host = \"notes",
                "host = \"paapeos",
                "forward_auth.apps.notes.host",
            ),
            (
                "service = \"notes\"",
                "service = \"other\"",
                "forward_auth.apps.notes.service",
            ),
            (
                "service = \"notes\"",
                "service = \"notes\"\nskip = [\"/\"]",
                "forward_auth.apps.notes.skip",
            ),
        ] {
            assert!(good.contains(from), "{from}");
            let error = Settings::from_toml(&good.replace(from, to)).expect_err(to);
            assert!(error.to_string().contains(named), "{to}: {error}");
        }
        let example = include_str!("../../../config.example.toml");
        let block: String = example
            .lines()
            .skip_while(|line| *line != "# [forward_auth]")
            .take_while(|line| line.starts_with('#'))
            .map(|line| format!("{}\n", line.trim_start_matches('#').trim_start()))
            .collect();
        let start = good.split("[forward_auth").next().unwrap();
        let link = "[[apps]]\nname = \"Wiki\"\nurl = \"https://wiki.home.example.org\"\n";
        let settings = Settings::from_toml(&format!("{start}{link}{block}"))
            .expect("the commented [forward_auth] of config.example.toml must stay valid");
        assert_eq!(settings.config.forward_auth.unwrap().apps.len(), 1);
    }

    #[test]
    fn the_openid_provider_is_refused_at_start_without_what_it_rests_on() {
        let start = "[server]\npublic_url = \"https://paapeos.home.example.org\"\n\
                     [auth]\nmode = \"token\"\n[[auth.tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08\"\n\
                     [[apps]]\nname = \"Models\"\nurl = \"https://models.home.example.org\"\n";
        let example = include_str!("../../../config.example.toml");
        let block: String = example
            .lines()
            .skip_while(|line| *line != "# [openid_provider.clients.models]")
            .take_while(|line| line.starts_with('#'))
            .map(|line| format!("{}\n", line.trim_start_matches('#').trim_start()))
            .collect();
        let good = format!("{start}{block}");
        let read = Settings::from_toml(&good)
            .expect("the commented [openid_provider] of config.example.toml must stay valid");
        assert_eq!(read.config.openid_provider.unwrap().clients.len(), 1);
        for (from, to, named) in [
            ("mode = \"token\"", "mode = \"open\"", "auth.mode"),
            ("https://paapeos", "http://paapeos", "server.public_url"),
            (
                "link = \"models\"",
                "link = \"other\"",
                "clients.models.link",
            ),
        ] {
            assert!(good.contains(from), "{from}");
            let error = Settings::from_toml(&good.replace(from, to)).expect_err(to);
            assert!(error.to_string().contains(named), "{to}: {error}");
        }
    }

    #[test]
    fn the_node_label_is_one_only_the_cluster_runner_writes() {
        assert!(paapeos_providers::kubernetes_jobs::NODE_LABEL
            .starts_with(paapeos_app::pool::CLUSTER_LABEL_PREFIX));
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

    #[test]
    fn comms_is_off_unless_asked_for_and_checked_when_given() {
        let defaults = Settings::from_toml("").unwrap();
        assert!(!defaults.config.comms.enabled);
        assert!(defaults.config.comms.channels.is_empty());
        let on = Settings::from_toml(
            "[comms]\nenabled = true\n[comms.channels.inbox]\nadapter = \"centre\"\n\
             [[comms.routes]]\nkinds = [\"alert\"]\nchannels = [\"inbox\"]\n",
        )
        .unwrap();
        assert!(on.config.comms.enabled);
        assert!(Settings::from_toml(
            "[comms]\nenabled = true\n[[comms.routes]]\nchannels = [\"mail\"]\n"
        )
        .is_err());
        assert!(Settings::from_toml("[comms]\nsend = true\n").is_err());
        assert!(
            Settings::from_toml("[comms.quiet_hours]\nstart = \"25:00\"\nend = \"07:00\"\n")
                .is_err()
        );
    }

    #[test]
    fn the_commented_settings_and_interface_of_the_example_are_valid() {
        let example = include_str!("../../../config.example.toml");
        let block: String = example
            .lines()
            .skip_while(|line| *line != "# [settings]")
            .take_while(|line| line.starts_with('#'))
            .map(|line| {
                let line = line.trim_start_matches('#').trim_start();
                // Comments after a value are the file's own.
                let line = line.split("   #").next().unwrap_or(line);
                format!("{line}\n")
            })
            .collect();
        let interface: String = example
            .lines()
            .skip_while(|line| *line != "# [interface]")
            .take_while(|line| line.starts_with('#'))
            .map(|line| format!("{}\n", line.trim_start_matches('#').trim_start()))
            .collect();
        // The Unix example needs a drive to be absolute on Windows.
        #[cfg(windows)]
        let block = block.replace("/etc/paapeos/secrets", "C:/etc/paapeos/secrets");
        let settings = Settings::from_toml(&format!("{block}{interface}")).expect(
            "the commented [settings] and [interface] of config.example.toml must stay valid",
        );
        assert!(settings.policy.enabled);
        assert!(settings.policy.files_dir.is_some());
        assert!(settings.config.interface.hidden("ml"));
        assert!(Settings::from_toml("[settings]\nfiles_dir = \"relative\"\n").is_err());
        assert!(Settings::from_toml("[settings]\nwrite = true\n").is_err());
        assert!(Settings::from_toml("[interface]\ntheme = \"neon\"\n").is_err());
    }

    #[test]
    fn the_commented_comms_of_the_example_is_valid() {
        let example = include_str!("../../../config.example.toml");
        let block: String = example
            .lines()
            .skip_while(|line| *line != "# [comms]")
            .take_while(|line| line.starts_with('#'))
            .map(|line| format!("{}\n", line.trim_start_matches('#').trim_start()))
            .collect();
        assert!(block.starts_with("[comms]"), "{block}");
        let settings = Settings::from_toml(&block)
            .expect("the commented [comms] of config.example.toml must stay valid");
        assert!(settings.config.comms.enabled);
        assert!(!settings.config.comms.routes.is_empty());
    }

    #[test]
    fn updates_are_off_unless_asked_for_and_the_commented_example_is_valid() {
        let defaults = Settings::from_toml("").unwrap();
        assert!(!defaults.config.updates.enabled && !defaults.config.updates.apply);
        assert!(Settings::from_toml(
            "[updates]
apply = true
"
        )
        .is_err());
        let example = include_str!("../../../config.example.toml");
        let block: String = example
            .lines()
            .skip_while(|line| *line != "# [updates]")
            .take_while(|line| line.starts_with('#'))
            .map(|line| {
                let line = line.trim_start_matches('#').trim_start();
                // A comment after a value is TOML too.
                format!("{line}\n")
            })
            .collect();
        assert!(block.starts_with("[updates]"), "{block}");
        let settings = Settings::from_toml(&block)
            .expect("the commented [updates] of config.example.toml must stay valid");
        assert!(settings.config.updates.enabled);
        assert!(settings.config.updates.sources.osv);
        assert_eq!(settings.config.updates.clusters.len(), 1);
    }
}
