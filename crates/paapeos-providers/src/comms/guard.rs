//! Which addresses an HTTP channel may reach: the guard against a webhook
//! or push URL that points at the server's own network (SSRF).
//!
//! The check runs where the connection is made: the channel's HTTP client
//! resolves names through [`GuardedResolver`], which drops every refused
//! address, so a name whose DNS answer changes between a check and the
//! connection (DNS rebinding) still cannot reach a refused address. A URL
//! that names an IP is checked as written. Redirects are never followed,
//! and the environment's proxy settings are ignored, so the address
//! checked is the address connected to.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// What a channel's target may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TargetRules {
    /// Allow private, loopback and link-local addresses (a webhook on the
    /// homelab's own network). Off by default.
    pub allow_private: bool,
    /// Allow `http` as well as `https`. Off by default.
    pub allow_http: bool,
}

fn v4_refused(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        // Shared address space (carrier-grade NAT), 100.64.0.0/10.
        || (a == 100 && (64..128).contains(&b))
        // Benchmarking, 198.18.0.0/15; reserved, 240.0.0.0/4.
        || (a == 198 && (b == 18 || b == 19))
        || a >= 240
}

fn v6_refused(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return v4_refused(v4);
    }
    let first = ip.segments()[0];
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        // Link-local fe80::/10, unique local fc00::/7, documentation
        // 2001:db8::/32, the NAT64 prefix 64:ff9b::/96.
        || (first & 0xffc0) == 0xfe80
        || (first & 0xfe00) == 0xfc00
        || (first == 0x2001 && ip.segments()[1] == 0x0db8)
        || (first == 0x0064 && ip.segments()[1] == 0xff9b)
}

/// Whether `ip` is refused when private targets are not allowed: private,
/// loopback, link-local (cloud metadata services among them), unique
/// local, shared, reserved, documentation, multicast and unspecified
/// addresses, also when written as IPv4 inside IPv6.
///
/// # Examples
///
/// ```
/// use paapeos_providers::comms::refused_address;
///
/// assert!(refused_address("169.254.169.254".parse().unwrap()));
/// assert!(refused_address("::ffff:127.0.0.1".parse().unwrap()));
/// assert!(refused_address("10.1.2.3".parse().unwrap()));
/// assert!(!refused_address("9.9.9.9".parse().unwrap()));
/// ```
#[must_use]
pub fn refused_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4_refused(v4),
        IpAddr::V6(v6) => v6_refused(v6),
    }
}

impl TargetRules {
    /// Whether the rules let a connection reach `ip`.
    #[must_use]
    pub fn allows(&self, ip: IpAddr) -> bool {
        self.allow_private || !refused_address(ip)
    }

    /// Checks a channel's URL: `https` (or `http` when allowed), a host,
    /// no credentials in it, and a literal IP the rules allow.
    ///
    /// # Errors
    ///
    /// A sentence saying what is wrong.
    pub fn check_url(&self, url: &reqwest::Url) -> Result<(), String> {
        match url.scheme() {
            "https" => {}
            "http" if self.allow_http => {}
            "http" => return Err("the URL must use https (or set allow_http = true)".to_string()),
            other => return Err(format!("the URL's scheme \"{other}\" is not http or https")),
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err("the URL holds a user or a password; credentials go in a file".to_string());
        }
        match url.host() {
            None => Err("the URL has no host".to_string()),
            Some(url::Host::Ipv4(ip)) if !self.allows(IpAddr::V4(ip)) => Err(format!(
                "{ip} is a private or reserved address (set allow_private = true for a target on your own network)"
            )),
            Some(url::Host::Ipv6(ip)) if !self.allows(IpAddr::V6(ip)) => Err(format!(
                "{ip} is a private or reserved address (set allow_private = true for a target on your own network)"
            )),
            Some(_) => Ok(()),
        }
    }
}

/// Resolves names and keeps only the addresses the rules allow.
pub(crate) struct GuardedResolver(pub(crate) TargetRules);

impl reqwest::dns::Resolve for GuardedResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let rules = self.0;
        let host = name.as_str().to_string();
        Box::pin(async move {
            let found = tokio::net::lookup_host((host.as_str(), 0)).await?;
            let allowed: Vec<SocketAddr> =
                found.filter(|address| rules.allows(address.ip())).collect();
            if allowed.is_empty() {
                return Err(format!(
                    "{host} resolves only to private or reserved addresses, which this channel may not reach"
                )
                .into());
            }
            Ok(Box::new(allowed.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_and_reserved_addresses_are_refused() {
        for text in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.5.4",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "192.0.2.10",
            "198.18.0.1",
            "240.0.0.1",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "2001:db8::1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
        ] {
            let ip: IpAddr = text.parse().unwrap();
            assert!(refused_address(ip), "{text}");
            assert!(TargetRules {
                allow_private: true,
                allow_http: false
            }
            .allows(ip));
        }
        for text in ["9.9.9.9", "2606:4700::1111", "100.128.0.1"] {
            assert!(!refused_address(text.parse().unwrap()), "{text}");
        }
    }

    #[test]
    fn urls_are_checked_as_written() {
        let rules = TargetRules::default();
        let check = |text: &str| rules.check_url(&reqwest::Url::parse(text).unwrap());
        assert!(check("https://hooks.example.com/x").is_ok());
        assert!(check("http://hooks.example.com/x").is_err());
        assert!(check("https://127.0.0.1/x").is_err());
        assert!(check("https://[::1]/x").is_err());
        assert!(check("https://[::ffff:169.254.169.254]/x").is_err());
        assert!(check("https://user:pw@hooks.example.com/x").is_err());
        assert!(check("ftp://hooks.example.com/x").is_err());
        let open = TargetRules {
            allow_private: true,
            allow_http: true,
        };
        assert!(open
            .check_url(&reqwest::Url::parse("http://192.0.2.7:8080/x").unwrap())
            .is_ok());
    }
}
