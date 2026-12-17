//! Certificates the house trusts, and who may reach each service (ADR 33).
//!
//! Two halves that share one threat: an authority a device trusts, and a
//! service someone can reach, are both ways into the house.
//!
//! - [`certs`]: who issues the house's certificates (a neutral
//!   [`certs::CertificateIssuer`] port), whether an internal authority is
//!   limited to the house's names ([`certs::judge`]), and what each address
//!   really serves ([`certs::ServedState`]).
//! - [`reach`]: the reach each service is declared to have
//!   ([`reach::Reach`]), what paapeOS observes through read-only ports
//!   ([`reach::PublishedRoutes`], [`reach::PageProbe`]), and the pure
//!   comparison of the two ([`reach::compare`]). "Not known" is a state of
//!   its own and never counts as staying in the house.
//! - [`enforce`]: applying a reach through an adapter
//!   ([`enforce::ReachEnforcer`]), shown first, checked after and undone
//!   when what had to keep working stops answering.
//!
//! Nothing here does I/O.

pub mod certs;
pub mod enforce;
pub mod reach;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// A network of addresses, such as `192.0.2.0/24` or `2001:db8::/32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Network {
    /// Its first address (the host bits are cleared).
    pub address: IpAddr,
    /// How many leading bits are fixed.
    pub prefix: u8,
}

impl Network {
    /// Reads `192.0.2.0/24`, `2001:db8::/32`, or a bare address (a network
    /// of one).
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::exposure::Network;
    ///
    /// let house = Network::parse("192.0.2.0/24").unwrap();
    /// assert!(house.contains("192.0.2.40".parse().unwrap()));
    /// assert!(!house.contains("203.0.113.9".parse().unwrap()));
    /// assert!(Network::parse("192.0.2.0/33").is_none());
    /// ```
    #[must_use]
    pub fn parse(text: &str) -> Option<Network> {
        let text = text.trim();
        let (address, prefix) = match text.split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text, None),
        };
        let address: IpAddr = address.parse().ok()?;
        let most = if address.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(prefix) => prefix.parse::<u8>().ok().filter(|bits| *bits <= most)?,
            None => most,
        };
        Some(Network {
            address: mask(address, prefix),
            prefix,
        })
    }

    /// Whether `address` is in this network.
    #[must_use]
    pub fn contains(&self, address: IpAddr) -> bool {
        let address = match address {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(address, IpAddr::V4),
            IpAddr::V4(_) => address,
        };
        address.is_ipv4() == self.address.is_ipv4() && mask(address, self.prefix) == self.address
    }

    /// Whether every address of `other` is in this network.
    #[must_use]
    pub fn covers(&self, other: &Network) -> bool {
        other.prefix >= self.prefix && self.contains(other.address)
    }
}

impl std::fmt::Display for Network {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.address, self.prefix)
    }
}

impl Serialize for Network {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Network {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Network::parse(&text)
            .ok_or_else(|| serde::de::Error::custom(format!("{text:?} is not a network")))
    }
}

fn mask(address: IpAddr, prefix: u8) -> IpAddr {
    match address {
        IpAddr::V4(v4) => {
            let bits = u32::from(v4);
            let kept = if prefix == 0 {
                0
            } else {
                u32::MAX << (32 - u32::from(prefix))
            };
            IpAddr::V4((bits & kept).into())
        }
        IpAddr::V6(v6) => {
            let bits = u128::from(v6);
            let kept = if prefix == 0 {
                0
            } else {
                u128::MAX << (128 - u32::from(prefix))
            };
            IpAddr::V6((bits & kept).into())
        }
    }
}

/// The house's own names and addresses (`[exposure] house_domains` and
/// `house_networks`): what an internal authority may speak for, and what
/// counts as inside. Declared by the owner, never guessed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct House {
    /// Domains whose names, and those under them, are the house's, such as
    /// `home.example.org`.
    #[serde(default)]
    pub domains: Vec<String>,
    /// The house's networks, such as `192.0.2.0/24`.
    #[serde(default)]
    pub networks: Vec<Network>,
}

impl House {
    /// Whether nothing was declared.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.domains.is_empty() && self.networks.is_empty()
    }

    /// Whether `name` is one of the house's domains or under one.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::exposure::House;
    ///
    /// let house = House { domains: vec!["home.example.org".into()], networks: vec![] };
    /// assert!(house.owns_name("nas.home.example.org"));
    /// assert!(house.owns_name("HOME.example.org."));
    /// assert!(!house.owns_name("evilhome.example.org"));
    /// assert!(!house.owns_name("example.org"));
    /// ```
    #[must_use]
    pub fn owns_name(&self, name: &str) -> bool {
        let name = normal(name);
        self.domains.iter().any(|domain| {
            let domain = normal(domain);
            !domain.is_empty() && (name == domain || name.ends_with(&format!(".{domain}")))
        })
    }

    /// Whether `address` is in one of the house's networks.
    #[must_use]
    pub fn owns_address(&self, address: IpAddr) -> bool {
        self.networks
            .iter()
            .any(|network| network.contains(address))
    }

    /// Whether every address of `network` is the house's.
    #[must_use]
    pub fn owns_network(&self, network: &Network) -> bool {
        self.networks.iter().any(|own| own.covers(network))
    }
}

/// `name` lowercase, without a leading `.` or `*.` or a trailing dot.
#[must_use]
pub fn normal(name: &str) -> String {
    name.trim()
        .trim_start_matches("*.")
        .trim_start_matches('.')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

/// Where an address is, seen from the house.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// In one of the house's networks, or a private or loopback address.
    House,
    /// A carrier-grade NAT address (100.64.0.0/10), where mesh VPNs put
    /// their devices.
    Vpn,
    /// Anything else: reachable from the internet, or at least not known
    /// to be the house's.
    Internet,
}

/// Where `address` is, seen from `house`.
///
/// # Examples
///
/// ```
/// use paapeos_core::exposure::{place, House, Network, Place};
///
/// let house = House { domains: vec![], networks: vec![Network::parse("192.0.2.0/24").unwrap()] };
/// assert_eq!(place(&house, "192.0.2.8".parse().unwrap()), Place::House);
/// assert_eq!(place(&house, "10.0.0.8".parse().unwrap()), Place::House);
/// assert_eq!(place(&house, "100.70.0.1".parse().unwrap()), Place::Vpn);
/// assert_eq!(place(&house, "203.0.113.9".parse().unwrap()), Place::Internet);
/// ```
#[must_use]
pub fn place(house: &House, address: IpAddr) -> Place {
    use crate::network::address::{reach, Reach};
    if house.owns_address(address) {
        return Place::House;
    }
    match reach(address) {
        Reach::Private | Reach::Loopback => Place::House,
        Reach::SharedNat => Place::Vpn,
        Reach::Public | Reach::Reserved => Place::Internet,
    }
}

/// `[exposure]` (ADR 33): the house's names and networks, the VPN's
/// networks, and whether a reach may be applied.
///
/// # Examples
///
/// ```
/// use paapeos_core::config::Config;
///
/// let config = Config::from_toml(
///     "[exposure]\nhouse_domains = [\"home.example.org\"]\nhouse_networks = [\"192.0.2.0/24\"]\n",
/// ).unwrap();
/// assert!(config.exposure.house().owns_name("nas.home.example.org"));
/// assert!(!config.exposure.apply);
/// assert!(Config::from_toml("[exposure]\nhouse_networks = [\"192.0.2.0/33\"]\n").is_err());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Domains that are the house's, such as `home.example.org`.
    #[serde(default)]
    pub house_domains: Vec<String>,
    /// Networks that are the house's, such as `192.0.2.0/24`.
    #[serde(default)]
    pub house_networks: Vec<Network>,
    /// Networks of the house's VPN, let in for a service declared `vpn`.
    #[serde(default)]
    pub vpn_networks: Vec<Network>,
    /// Whether an operator may apply a reach (write network policies and
    /// allow-lists). Off by default.
    #[serde(default)]
    pub apply: bool,
    /// Whether each service's page is asked once to see whether it asks for
    /// sign-in. On by default.
    #[serde(default = "yes")]
    pub probe: bool,
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            house_domains: Vec::new(),
            house_networks: Vec::new(),
            vpn_networks: Vec::new(),
            apply: false,
            probe: true,
        }
    }
}

impl Settings {
    /// The house these settings declare.
    #[must_use]
    pub fn house(&self) -> House {
        House {
            domains: self.house_domains.iter().map(|d| normal(d)).collect(),
            networks: self.house_networks.clone(),
        }
    }
}
