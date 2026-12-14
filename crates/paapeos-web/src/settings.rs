//! The `[server]` section of the configuration file: what the web interface
//! needs and the kernel does not.

use paapeos_core::presentation::i18n::Lang;
use serde::Deserialize;

/// How the server listens and how its pages look.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ServerSettings {
    /// Address and port to listen on.
    pub listen: String,
    /// Name shown in every page title.
    pub title: String,
    /// Language used when the browser asks for none of the supported ones.
    pub default_lang: Lang,
    /// Seconds between automatic page refreshes. 0 turns it off. Readers
    /// can turn it off for themselves.
    pub refresh_seconds: u64,
    /// Seconds a page waits for its data. When they take longer, the page
    /// says it is still loading and asks again; the load goes on meanwhile.
    pub deadline_seconds: u64,
}

impl ServerSettings {
    /// How long a page waits for its data, at least one second.
    #[must_use]
    pub fn deadline(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.deadline_seconds.max(1))
    }
}

impl Default for ServerSettings {
    fn default() -> Self {
        ServerSettings {
            listen: "0.0.0.0:8080".to_string(),
            title: "paapeOS".to_string(),
            default_lang: Lang::En,
            refresh_seconds: 30,
            deadline_seconds: 3,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str) -> Result<ServerSettings, toml::de::Error> {
        toml::from_str(raw)
    }

    #[test]
    fn defaults_fill_what_is_missing() {
        let settings = parse("title = \"Home\"\n").unwrap();
        assert_eq!(settings.title, "Home");
        assert_eq!(settings.listen, "0.0.0.0:8080");
        assert_eq!(settings.default_lang, Lang::En);
        assert_eq!(settings.deadline(), std::time::Duration::from_secs(3));
        assert_eq!(
            parse("deadline_seconds = 0\n").unwrap().deadline(),
            std::time::Duration::from_secs(1)
        );
    }

    #[test]
    fn languages_are_tags_and_unknown_ones_are_refused() {
        assert_eq!(
            parse("default_lang = \"pt-BR\"\n").unwrap().default_lang,
            Lang::Pt
        );
        assert!(parse("default_lang = \"de\"\n").is_err());
        assert!(parse("listen_on = \"x\"\n").is_err());
    }
}
