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
    /// The address people reach this server at, such as
    /// `https://paapeos.example.org`: the base of the link and the QR code a
    /// device shows when it signs in from another device. When unset, each
    /// request gives it: its `Host` header, and `X-Forwarded-Proto` when a
    /// reverse proxy sets it (else `http`).
    pub public_url: Option<String>,
    /// The addresses of the reverse proxies in front of this server, or the
    /// networks they get theirs from (`192.0.2.0/24`). Only
    /// a request from one of them may say, in `X-Forwarded-For`, where its
    /// client is; any other request is taken to come from the address that
    /// opened the connection. Empty by default: nothing is trusted.
    pub trusted_proxies: Vec<paapeos_core::exposure::Network>,
    /// The networks whose devices are taken to be near the administrator: a
    /// request to sign in from one of them has a verification code of two
    /// digits, any other one of six (ADR 86). By default this machine and
    /// the private and link-local ranges. Leave a network out, such as one
    /// for guests, by listing the others.
    pub local_networks: Vec<paapeos_core::exposure::Network>,
    /// The visual shell (a desktop and a phone drawn from the API) at
    /// `/shell`, and its routes. Off by default: the current interface stays
    /// as it is, and every shell route answers 404.
    pub shell: bool,
}

/// `[server] local_networks` when it is not set: loopback, the private ranges
/// of RFC 1918 and RFC 4193, and link-local.
const LOCAL_NETWORKS: [&str; 8] = [
    "127.0.0.0/8",
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "169.254.0.0/16",
    "::1/128",
    "fc00::/7",
    "fe80::/10",
];

impl ServerSettings {
    /// Whether `address` is of `[server] local_networks`.
    #[must_use]
    pub fn is_local(&self, address: std::net::IpAddr) -> bool {
        let address = address.to_canonical();
        self.local_networks
            .iter()
            .any(|network| network.contains(address))
    }

    /// `public_url` without the slash it may end with, when it is an
    /// `http` or `https` address.
    ///
    /// # Errors
    ///
    /// A sentence naming the key when it is set to anything else.
    pub fn public_base(&self) -> Result<Option<String>, String> {
        let Some(url) = &self.public_url else {
            return Ok(None);
        };
        let url = url.trim().trim_end_matches('/');
        let host = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .unwrap_or_default();
        if host.is_empty() || host.contains(['?', '#', ' ', '@']) {
            return Err(format!(
                "server.public_url must be an http:// or https:// address, such as https://paapeos.example.org (got {url:?})"
            ));
        }
        Ok(Some(url.to_string()))
    }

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
            public_url: None,
            trusted_proxies: Vec::new(),
            local_networks: LOCAL_NETWORKS
                .iter()
                .filter_map(|network| paapeos_core::exposure::Network::parse(network))
                .collect(),
            shell: false,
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
    fn the_shell_is_off_unless_asked_for() {
        assert!(!parse("").unwrap().shell);
        assert!(parse("shell = true\n").unwrap().shell);
    }

    #[test]
    fn trusted_proxies_are_addresses_or_networks() {
        assert!(parse("").unwrap().trusted_proxies.is_empty());
        let settings =
            parse("trusted_proxies = [\"192.0.2.1\", \"2001:db8::1\", \"198.51.100.0/24\"]\n")
                .unwrap();
        let trusts = |address: &str| {
            let address = address.parse().unwrap();
            settings.trusted_proxies.iter().any(|p| p.contains(address))
        };
        assert!(trusts("192.0.2.1") && trusts("2001:db8::1") && trusts("198.51.100.77"));
        assert!(!trusts("192.0.2.2"));
        assert!(parse("trusted_proxies = [\"proxy.example.org\"]\n").is_err());
    }

    #[test]
    fn local_networks_are_the_private_ranges_unless_listed() {
        let local =
            |raw: &str, address: &str| parse(raw).unwrap().is_local(address.parse().unwrap());
        for address in [
            "127.0.0.1",
            "10.42.0.9",
            "172.31.1.1",
            "192.168.77.9",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(local("", address), "{address}");
        }
        for address in ["192.0.2.1", "172.32.0.1", "203.0.113.9", "2001:db8::1"] {
            assert!(!local("", address), "{address}");
        }
        let one = "local_networks = [\"192.0.2.0/25\"]\n";
        assert!(local(one, "192.0.2.1") && !local(one, "192.0.2.200") && !local(one, "10.0.0.1"));
    }

    #[test]
    fn the_public_address_is_an_http_url_without_a_final_slash() {
        let base = |raw: &str| parse(raw).unwrap().public_base();
        assert_eq!(base(""), Ok(None));
        assert_eq!(
            base("public_url = \"https://paapeos.example.org/\"\n"),
            Ok(Some("https://paapeos.example.org".to_string()))
        );
        assert_eq!(
            base("public_url = \"http://192.0.2.10:8080/lab\"\n"),
            Ok(Some("http://192.0.2.10:8080/lab".to_string()))
        );
        for wrong in [
            "paapeos.example.org",
            "ftp://x",
            "https://",
            "https://a?b=c",
        ] {
            assert!(
                base(&format!("public_url = \"{wrong}\"\n")).is_err(),
                "{wrong}"
            );
        }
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
