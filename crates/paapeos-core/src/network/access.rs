//! Remote access: a way into the lab from outside, an overlay, a mesh, an
//! onion service or a tunnel, with the devices (peers) that may use it.
//!
//! Enrolling a device gives it a way in, so it is off until the owner
//! turns it on (`[network] remote_access`). What enrolling gives back is a
//! secret (a private key, a pre-authentication key): it is shown once to
//! the person who asked and never stored, logged or audited by paapeOS.

use super::address::{reach, Reach};
use crate::ports::ProviderResult;
use crate::Section;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// What kind of way in it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AccessKind {
    /// Devices join a private network laid over the internet, with a
    /// coordination server (a mesh VPN's control plane).
    Mesh,
    /// Devices reach one server of the lab through an encrypted tunnel to
    /// a public address and port.
    Tunnel,
    /// An overlay through a relay the lab dials out to.
    Overlay,
    /// An onion service.
    Onion,
    /// A kind this build does not know.
    #[serde(other)]
    Unknown,
}

/// A device that may use the way in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    /// Its id at the service: what [`AccessPath::revoke`] takes.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Whose it is, when the service says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Its addresses inside the private network.
    #[serde(default)]
    pub addresses: Vec<String>,
    /// Whether it is connected now, when the service knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub online: Option<bool>,
    /// When it was last heard from (Unix seconds), when the service says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<u64>,
    /// Whether it may connect at all.
    pub enabled: bool,
}

/// The address devices dial to come in, as the adapter knows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    /// The host as written (a name or an address).
    pub host: String,
    /// What it resolves to; empty when it did not resolve.
    pub addresses: Vec<IpAddr>,
}

/// Why a way in cannot work from outside, in plain words a front end
/// translates by its slug.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "issue", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ProbeIssue {
    /// paapeOS does not know which address devices dial.
    NoEndpoint,
    /// The name devices dial does not resolve.
    Unresolved {
        /// The name.
        host: String,
    },
    /// It is a private address: only devices inside the lab reach it.
    PrivateAddress {
        /// The address.
        address: String,
    },
    /// The lab is behind carrier-grade NAT: nothing from outside reaches
    /// that address.
    SharedNat {
        /// The address.
        address: String,
    },
    /// It is the machine itself, or a reserved address.
    NotRoutable {
        /// The address.
        address: String,
    },
    /// The service did not answer.
    Unreachable {
        /// Its error.
        detail: String,
    },
    /// An issue this build does not know.
    #[serde(other)]
    Unknown,
}

/// Whether a way in can work from outside, and if not, why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Probe {
    /// `true` when nothing paapeOS can see stops it.
    pub works: bool,
    /// What stops it, most important first.
    pub issues: Vec<ProbeIssue>,
}

/// What paapeOS can tell about reaching `endpoint` from outside.
///
/// Mesh and overlay services need their coordination server to be reached;
/// a tunnel needs its own address. Either way: a name that does not
/// resolve, a private address, carrier-grade NAT or a reserved address
/// cannot work from the internet. A public address may still be blocked by
/// a firewall paapeOS cannot see, which the screen says.
///
/// # Examples
///
/// ```
/// use paapeos_core::network::access::{probe, Endpoint, ProbeIssue};
///
/// let inside = Endpoint { host: "vpn.example.org".into(), addresses: vec!["192.168.1.2".parse().unwrap()] };
/// let found = probe(Some(&inside));
/// assert!(!found.works);
/// assert!(matches!(found.issues[0], ProbeIssue::PrivateAddress { .. }));
/// assert!(!probe(None).works);
/// ```
#[must_use]
pub fn probe(endpoint: Option<&Endpoint>) -> Probe {
    let Some(endpoint) = endpoint else {
        return Probe {
            works: false,
            issues: vec![ProbeIssue::NoEndpoint],
        };
    };
    if endpoint.addresses.is_empty() {
        return Probe {
            works: false,
            issues: vec![ProbeIssue::Unresolved {
                host: endpoint.host.clone(),
            }],
        };
    }
    let mut issues = Vec::new();
    let mut public = false;
    for address in &endpoint.addresses {
        let text = address.to_string();
        match reach(*address) {
            Reach::Public => public = true,
            Reach::Private => issues.push(ProbeIssue::PrivateAddress { address: text }),
            Reach::SharedNat => issues.push(ProbeIssue::SharedNat { address: text }),
            Reach::Loopback | Reach::Reserved => {
                issues.push(ProbeIssue::NotRoutable { address: text });
            }
        }
    }
    if public {
        issues.clear();
    }
    Probe {
        works: public,
        issues,
    }
}

/// How a one-time configuration is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ConfigFormat {
    /// A WireGuard configuration file, also read as a QR code by the
    /// mobile apps.
    WireguardFile,
    /// A command to run on the device.
    Command,
    /// A format this build does not know.
    #[serde(other)]
    Unknown,
}

/// What enrolling a device gives back: shown once, never kept.
///
/// Its `Debug` leaves the secret out, so a log line or a panic message
/// cannot carry it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enrolment {
    /// The device's name, as asked.
    pub device: String,
    /// Its peer id, when the service made one already.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
    /// How to use the configuration.
    pub format: ConfigFormat,
    /// The configuration itself, with its secret: as text, and the same
    /// text is what a QR code carries.
    pub config: String,
    /// When the secret stops working (Unix seconds), when it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<u64>,
}

impl std::fmt::Debug for Enrolment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Enrolment")
            .field("device", &self.device)
            .field("peer", &self.peer)
            .field("format", &self.format)
            .field("config", &"<shown once, never kept>")
            .field("expires", &self.expires)
            .finish()
    }
}

/// A way into the lab from outside. An **outbound** port; adapters
/// translate each product's API.
#[async_trait]
pub trait AccessPath: Send + Sync {
    /// What kind of way in it is.
    fn kind(&self) -> AccessKind;

    /// The devices that may use it.
    ///
    /// # Errors
    ///
    /// A [`crate::ports::ProviderError`] when the service cannot be asked.
    async fn peers(&self) -> ProviderResult<Vec<Peer>>;

    /// The address devices dial, resolved; `None` when the adapter does
    /// not know it.
    ///
    /// # Errors
    ///
    /// A [`crate::ports::ProviderError`] when the service cannot be asked.
    async fn endpoint(&self) -> ProviderResult<Option<Endpoint>>;

    /// Lets a new device called `device` in, and returns its one-time
    /// configuration. Called only by the use case, for an operator who
    /// confirmed, when the owner turned remote access on.
    ///
    /// # Errors
    ///
    /// A [`crate::ports::ProviderError`] when the service refused.
    async fn enrol(&self, device: &str) -> ProviderResult<Enrolment>;

    /// Takes the peer `peer` out: it cannot come in any more.
    ///
    /// # Errors
    ///
    /// [`crate::ports::ProviderError::NotFound`] when there is no such
    /// peer.
    async fn revoke(&self, peer: &str) -> ProviderResult<()>;
}

/// One way in as the network module lists it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessView {
    /// The source's id.
    pub id: String,
    /// The source's name.
    pub name: String,
    /// What kind of way in it is.
    pub kind: AccessKind,
    /// Its devices.
    pub peers: Section<Vec<Peer>>,
    /// Whether it can work from outside.
    pub probe: Section<Probe>,
}

/// Whether `device` is a name a device may be enrolled under: 1 to 63
/// letters, digits, `-` and `_`, not starting with `-`.
///
/// # Examples
///
/// ```
/// use paapeos_core::network::access::valid_device;
///
/// assert!(valid_device("ana-phone"));
/// assert!(!valid_device("ana phone"));
/// assert!(!valid_device(""));
/// ```
#[must_use]
pub fn valid_device(device: &str) -> bool {
    (1..=63).contains(&device.len())
        && !device.starts_with('-')
        && device
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Whether `peer` is an id an adapter may put in a path: 1 to 64 letters,
/// digits, `-` and `_`.
#[must_use]
pub fn valid_peer(peer: &str) -> bool {
    (1..=64).contains(&peer.len())
        && peer
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(host: &str, addresses: &[&str]) -> Endpoint {
        Endpoint {
            host: host.into(),
            addresses: addresses.iter().map(|a| a.parse().unwrap()).collect(),
        }
    }

    #[test]
    fn the_probe_says_why_it_cannot_work() {
        assert_eq!(
            probe(Some(&at("vpn.example.org", &[]))).issues,
            vec![ProbeIssue::Unresolved {
                host: "vpn.example.org".into()
            }]
        );
        assert!(matches!(
            probe(Some(&at("x", &["100.80.1.1"]))).issues[0],
            ProbeIssue::SharedNat { .. }
        ));
        assert!(matches!(
            probe(Some(&at("x", &["127.0.0.1"]))).issues[0],
            ProbeIssue::NotRoutable { .. }
        ));
        let public = probe(Some(&at("x", &["10.0.0.1", "9.9.9.9"])));
        assert!(public.works && public.issues.is_empty());
    }

    #[test]
    fn an_enrolment_never_shows_its_secret_in_debug() {
        let enrolment = Enrolment {
            device: "phone".into(),
            peer: None,
            format: ConfigFormat::Command,
            config: "tailscale up --authkey SECRETKEY".into(),
            expires: None,
        };
        assert!(!format!("{enrolment:?}").contains("SECRETKEY"));
    }

    #[test]
    fn peer_ids_and_device_names_are_plain() {
        assert!(valid_peer("12"));
        assert!(!valid_peer("../12"));
        assert!(!valid_device("-x"));
    }
}
