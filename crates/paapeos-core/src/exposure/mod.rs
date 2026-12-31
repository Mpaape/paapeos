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
pub mod within;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::PathBuf;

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
    /// Namespaces let in to a service's pods besides the ingress
    /// controller's, when a reach is applied (metrics, a tunnel's
    /// connector).
    #[serde(default)]
    pub allow_namespaces: Vec<String>,
    /// Whether an operator may apply a reach (write network policies and
    /// allow-lists). Off by default.
    #[serde(default)]
    pub apply: bool,
    /// Whether each service's page is asked once to see whether it asks for
    /// sign-in. On by default.
    #[serde(default = "yes")]
    pub probe: bool,
    /// The certificate that signs the profile for iPhone, iPad and Mac: a
    /// PEM file with the chain after it. With `profile_key` or not at all.
    #[serde(default)]
    pub profile_certificate: Option<PathBuf>,
    /// The PEM file of that certificate's private key.
    #[serde(default)]
    pub profile_key: Option<PathBuf>,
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
            allow_namespaces: Vec::new(),
            apply: false,
            probe: true,
            profile_certificate: None,
            profile_key: None,
        }
    }
}

impl Settings {
    /// Checks what one key says about another.
    ///
    /// # Errors
    ///
    /// A sentence naming the key at fault.
    pub fn validate(&self) -> Result<(), String> {
        match (&self.profile_certificate, &self.profile_key) {
            (Some(_), None) => {
                Err("exposure.profile_certificate needs exposure.profile_key".into())
            }
            (None, Some(_)) => {
                Err("exposure.profile_key needs exposure.profile_certificate".into())
            }
            _ => Ok(()),
        }
    }

    /// The house these settings declare.
    #[must_use]
    pub fn house(&self) -> House {
        House {
            domains: self.house_domains.iter().map(|d| normal(d)).collect(),
            networks: self.house_networks.clone(),
        }
    }
}

/// One issuer source and what it reported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IssuerSource {
    /// The service's id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// What it reported.
    pub view: crate::Section<certs::IssuerView>,
}

impl IssuerSource {
    /// How its issuers stand, or that it did not answer.
    #[must_use]
    pub fn health(&self) -> crate::model::Health {
        use crate::model::Health;
        match &self.view {
            crate::Section::NotConfigured => Health::Unknown,
            crate::Section::Failed(_) => Health::Down,
            crate::Section::Ready(view) => {
                if view
                    .issuers
                    .iter()
                    .any(|issuer| issuer.ready == Some(false) || issuer.authority_error.is_some())
                {
                    Health::Down
                } else if view.issuers.iter().any(|issuer| issuer.ready == Some(true)) {
                    Health::Up
                } else {
                    Health::Unknown
                }
            }
        }
    }
}

/// The house's certificates as paapeOS sees them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Certificates {
    /// Every issuer source; empty when none is configured.
    #[serde(default)]
    pub sources: Vec<IssuerSource>,
    /// The house's internal authority: the first internal issuer's
    /// certificate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority: Option<certs::Authority>,
    /// What its name constraints say, when there is an authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraint: Option<certs::Constraint>,
    /// What each `https` address of the registry serves.
    #[serde(default)]
    pub served: Vec<certs::Served>,
    /// The certificates paapeOS renews itself, and how that goes (ADR 55).
    #[serde(default)]
    pub renewals: Vec<certs::RenewalStatus>,
    /// Who signs the profile for iPhone, iPad and Mac (ADR 55), or why it is
    /// served unsigned.
    #[serde(default)]
    pub profile: crate::Section<certs::SignedBy>,
}

impl Certificates {
    /// Every certificate issued, with its source's id.
    pub fn issued(&self) -> impl Iterator<Item = (&str, &certs::Issued)> {
        self.sources.iter().flat_map(|source| {
            source
                .view
                .ready()
                .into_iter()
                .flat_map(|view| view.issued.iter().map(|i| (source.id.as_str(), i)))
        })
    }

    /// Every issuer, with its source's id.
    pub fn issuers(&self) -> impl Iterator<Item = (&str, &certs::Issuer)> {
        self.sources.iter().flat_map(|source| {
            source
                .view
                .ready()
                .into_iter()
                .flat_map(|view| view.issuers.iter().map(|i| (source.id.as_str(), i)))
        })
    }
}

/// Something to look at, as the Security screen lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "concern", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Concern {
    /// A service reached further than declared, or open without sign-in.
    Reach {
        /// The service's id.
        service: String,
        /// What differs.
        finding: reach::Finding,
    },
    /// An application of `[forward_auth.apps]` that can be reached without
    /// this server's sign-in (ADR 85).
    SignIn {
        /// Its name.
        name: String,
        /// Its host.
        host: String,
        /// Whether some route of the host asks this server.
        asked: bool,
        /// Whether the address that answers is a route of the host.
        by_route: bool,
        /// Whether that address asks for a sign-in of its own, and leaves
        /// the application open all the same, as it trusts the name sent to
        /// it.
        direct: bool,
        /// The address that answers.
        finding: reach::Finding,
    },
    /// The internal authority could speak for more than the house.
    Authority {
        /// What its constraints say.
        constraint: certs::Constraint,
    },
    /// An address serves something a browser warns about.
    Served {
        /// The address.
        address: String,
        /// What it serves.
        state: certs::ServedState,
    },
    /// An issued certificate that ended, ends soon or was not renewed.
    Issued {
        /// Its name.
        name: String,
        /// How it stands.
        state: certs::IssuedState,
    },
    /// A public address that leads to no service of the registry and was not
    /// declared for the internet.
    Open {
        /// The public host.
        host: String,
        /// What serves it.
        service: String,
        /// What carries it: `proxy`, `tunnel` or `route`.
        via: String,
    },
}

/// Everything the Security screen shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct View {
    /// The house's names and networks, as declared.
    pub house: House,
    /// Whether a reach may be applied (`[exposure] apply`).
    pub apply: bool,
    /// Each service: declared, observed, the difference.
    pub reach: reach::Comparison,
    /// The house's certificates.
    pub certificates: Certificates,
    /// What to look at, most serious first.
    pub concerns: Vec<Concern>,
    /// The applications that let in without this server's sign-in at an
    /// address of a cluster's own (ADR 85): told apart, because nobody on the
    /// network was seen to reach it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inside: Vec<InsideOnly>,
    /// The public addresses found on routes and tunnels that lead to no
    /// service of the registry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<reach::OpenRoute>,
}

/// An application that is to ask for this server's sign-in, and an address of
/// a cluster's own that lets in without it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InsideOnly {
    /// The application, for people.
    pub name: String,
    /// The address.
    pub address: String,
    /// Whether the cluster says that nothing on the network reaches it. When
    /// it does not, it is not known, and that does not mean it is safe.
    pub alone: bool,
}

/// What to look at in `reach` and `certificates` at `now`, most serious
/// first: what reaches beyond the house, then the authority, then what
/// browsers warn about, then certificates that end.
#[must_use]
pub fn concerns(reach: &reach::Comparison, certificates: &Certificates, now: u64) -> Vec<Concern> {
    let mut out: Vec<Concern> = reach
        .services
        .iter()
        .flat_map(|s| {
            s.findings.iter().map(|finding| Concern::Reach {
                service: s.service.id.clone(),
                finding: finding.clone(),
            })
        })
        .collect();
    if let Some(constraint) = certificates.constraint.as_ref().filter(|c| c.is_risk()) {
        out.push(Concern::Authority {
            constraint: constraint.clone(),
        });
    }
    for served in &certificates.served {
        if served.state.warns() {
            out.push(Concern::Served {
                address: served.address.clone(),
                state: served.state,
            });
        }
    }
    for (_, issued) in certificates.issued() {
        let state = issued.state(now);
        if !matches!(
            state,
            certs::IssuedState::Fine | certs::IssuedState::NotKnown
        ) {
            out.push(Concern::Issued {
                name: issued.name.clone(),
                state,
            });
        }
    }
    out
}
