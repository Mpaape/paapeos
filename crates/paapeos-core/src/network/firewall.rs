//! The firewall, read only: its zones, its rules, its port forwards, and
//! what is open to the outside, in plain words.
//!
//! paapeOS does not change a firewall. A change can cut its author off,
//! so ADR 28 allows one only where the product's API undoes it by itself
//! unless the author confirms within a time limit that the network still
//! works; no firewall adapter of this build has such an API.

use crate::ports::{ProviderError, ProviderResult};
use crate::Section;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// What a rule does with what it matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RuleAction {
    /// Lets it through.
    Pass,
    /// Drops it silently.
    Block,
    /// Refuses it, telling the sender.
    Reject,
    /// An action this build does not know.
    #[serde(other)]
    Unknown,
}

/// Which way a rule looks at traffic, relative to its zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Direction {
    /// Traffic entering the firewall through the zone.
    In,
    /// Traffic leaving through it.
    Out,
    /// Both ways.
    Any,
    /// A direction this build does not know.
    #[serde(other)]
    Unknown,
}

/// A network the firewall sits on: an interface or a group of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Zone {
    /// Its id at the firewall, as rules name it.
    pub id: String,
    /// Its name for people.
    pub name: String,
    /// Whether it faces the internet.
    pub outside: bool,
}

/// One filter rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallRule {
    /// Its id at the firewall.
    pub id: String,
    /// Whether it is in force.
    pub enabled: bool,
    /// What it does.
    pub action: RuleAction,
    /// The zones it applies to; empty for every zone.
    pub zones: Vec<String>,
    /// Which way.
    pub direction: Direction,
    /// The protocol, such as `TCP`; `any` for all.
    pub protocol: String,
    /// Where traffic comes from: an address, a network, an alias or `any`.
    pub source: String,
    /// Where it goes.
    pub destination: String,
    /// The destination port or range; empty for every port.
    pub port: String,
    /// The owner's description.
    pub description: String,
}

/// One port forward (destination NAT): traffic to a port of the firewall
/// sent on to a machine inside.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortForward {
    /// Its id at the firewall.
    pub id: String,
    /// Whether it is in force.
    pub enabled: bool,
    /// The zone it listens on.
    pub zone: String,
    /// The protocol.
    pub protocol: String,
    /// Who may use it: an address, a network or `any`.
    pub source: String,
    /// The port it listens on.
    pub port: String,
    /// The machine inside it sends to.
    pub target: String,
    /// The port there; empty for the same port.
    pub target_port: String,
    /// The owner's description.
    pub description: String,
}

/// Something open to the outside: who can reach what.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opening {
    /// The rule or forward that opens it.
    pub id: String,
    /// The zone facing the internet it is open on.
    pub zone: String,
    /// The protocol.
    pub protocol: String,
    /// The port or range; empty for every port.
    pub port: String,
    /// Who can reach it: `any` for anyone on the internet.
    pub from: String,
    /// What it reaches.
    pub to: String,
    /// Whether it is a port forward (else a rule).
    pub forward: bool,
    /// The owner's description.
    pub description: String,
}

fn anyone(source: &str) -> bool {
    matches!(source.trim(), "" | "any" | "*" | "0.0.0.0/0" | "::/0")
}

/// What is open to the outside: every enabled port forward on a zone that
/// faces the internet, and every enabled rule that passes traffic coming in
/// through such a zone.
///
/// # Examples
///
/// ```
/// use paapeos_core::network::firewall::{exposure, Direction, FirewallRule, RuleAction, Zone};
///
/// let zones = vec![Zone { id: "wan".into(), name: "WAN".into(), outside: true }];
/// let web = FirewallRule {
///     id: "1".into(), enabled: true, action: RuleAction::Pass, zones: vec!["wan".into()],
///     direction: Direction::In, protocol: "TCP".into(), source: "any".into(),
///     destination: "192.0.2.10".into(), port: "443".into(), description: "web".into(),
/// };
/// assert_eq!(exposure(&zones, &[web], &[]).len(), 1);
/// ```
#[must_use]
pub fn exposure(zones: &[Zone], rules: &[FirewallRule], forwards: &[PortForward]) -> Vec<Opening> {
    let outside: Vec<&Zone> = zones.iter().filter(|zone| zone.outside).collect();
    let facing = |id: &str| {
        outside
            .iter()
            .find(|zone| zone.id == id)
            .map(|zone| zone.name.clone())
    };
    let mut openings: Vec<Opening> = forwards
        .iter()
        .filter(|forward| forward.enabled)
        .filter_map(|forward| {
            Some(Opening {
                id: forward.id.clone(),
                zone: facing(&forward.zone)?,
                protocol: forward.protocol.clone(),
                port: forward.port.clone(),
                from: forward.source.clone(),
                to: if forward.target_port.is_empty() {
                    forward.target.clone()
                } else if forward.target.contains(':') {
                    // An IPv6 address, told apart from the port.
                    format!("[{}]:{}", forward.target, forward.target_port)
                } else {
                    format!("{}:{}", forward.target, forward.target_port)
                },
                forward: true,
                description: forward.description.clone(),
            })
        })
        .collect();
    for rule in rules {
        if !rule.enabled
            || rule.action != RuleAction::Pass
            || !matches!(rule.direction, Direction::In | Direction::Any)
        {
            continue;
        }
        let zones: Vec<String> = if rule.zones.is_empty() {
            outside.iter().map(|zone| zone.name.clone()).collect()
        } else {
            rule.zones.iter().filter_map(|id| facing(id)).collect()
        };
        for zone in zones {
            openings.push(Opening {
                id: rule.id.clone(),
                zone,
                protocol: rule.protocol.clone(),
                port: rule.port.clone(),
                from: if anyone(&rule.source) {
                    "any".to_string()
                } else {
                    rule.source.clone()
                },
                to: rule.destination.clone(),
                forward: false,
                description: rule.description.clone(),
            });
        }
    }
    openings
}

/// A certificate the service holds, and when it stops being valid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Certificate {
    /// Its name for people.
    pub name: String,
    /// The name it is for (common name).
    pub subject: String,
    /// When it stops being valid (Unix seconds).
    pub expires: u64,
    /// Whether the service uses it, when it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_use: Option<bool>,
}

/// A firewall. An **outbound** port, read only.
#[async_trait]
pub trait Firewall: Send + Sync {
    /// The networks it sits on.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the firewall cannot be asked.
    async fn zones(&self) -> ProviderResult<Vec<Zone>>;

    /// Its filter rules, in order.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the firewall cannot be asked.
    async fn rules(&self) -> ProviderResult<Vec<FirewallRule>>;

    /// Its port forwards.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Unsupported`] when the firewall's API has none.
    async fn forwards(&self) -> ProviderResult<Vec<PortForward>>;

    /// The addresses its DHCP server lent, when it serves DHCP.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Unsupported`] when it serves no DHCP.
    async fn leases(&self) -> ProviderResult<Vec<super::Lease>> {
        Err(ProviderError::Unsupported(
            "this firewall serves no DHCP".to_string(),
        ))
    }

    /// The certificates it holds.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Unsupported`] when its API does not list them.
    async fn certificates(&self) -> ProviderResult<Vec<Certificate>> {
        Err(ProviderError::Unsupported(
            "this firewall lists no certificates".to_string(),
        ))
    }
}

/// One firewall as the network module shows it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirewallView {
    /// The source's id.
    pub id: String,
    /// The source's name.
    pub name: String,
    /// What is open to the outside; failed when the rules cannot be read.
    pub exposure: Section<Vec<Opening>>,
    /// The networks it sits on.
    pub zones: Section<Vec<Zone>>,
    /// Its filter rules.
    pub rules: Section<Vec<FirewallRule>>,
    /// Its port forwards; not configured when its API has none.
    pub forwards: Section<Vec<PortForward>>,
    /// The addresses its DHCP server lent; not configured without DHCP.
    pub leases: Section<Vec<super::Lease>>,
    /// Its certificates, soonest to end first; not configured when its API
    /// does not list them.
    pub certificates: Section<Vec<Certificate>>,
}

/// How long before its end a certificate is said to end soon: 30 days.
pub const ENDING_SOON_SECONDS: u64 = 30 * 24 * 3600;

/// The certificates of `certificates` that end within
/// [`ENDING_SOON_SECONDS`] of `now`, or have ended.
///
/// # Examples
///
/// ```
/// use paapeos_core::network::firewall::{ending_soon, Certificate};
///
/// let soon = Certificate { name: "web".into(), subject: "example.org".into(), expires: 1_000 + 86_400, in_use: None };
/// let later = Certificate { expires: 1_000 + 90 * 86_400, ..soon.clone() };
/// assert_eq!(ending_soon(&[soon, later], 1_000).len(), 1);
/// ```
#[must_use]
pub fn ending_soon(certificates: &[Certificate], now: u64) -> Vec<&Certificate> {
    certificates
        .iter()
        .filter(|certificate| certificate.expires <= now.saturating_add(ENDING_SOON_SECONDS))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str, action: RuleAction, zones: &[&str], source: &str) -> FirewallRule {
        FirewallRule {
            id: id.into(),
            enabled: true,
            action,
            zones: zones.iter().map(|z| (*z).to_string()).collect(),
            direction: Direction::In,
            protocol: "TCP".into(),
            source: source.into(),
            destination: "192.0.2.10".into(),
            port: "22".into(),
            description: String::new(),
        }
    }

    #[test]
    fn only_what_passes_in_from_outside_is_open() {
        let zones = vec![
            Zone {
                id: "wan".into(),
                name: "WAN".into(),
                outside: true,
            },
            Zone {
                id: "lan".into(),
                name: "LAN".into(),
                outside: false,
            },
        ];
        let rules = vec![
            rule("inside", RuleAction::Pass, &["lan"], "any"),
            rule("blocked", RuleAction::Block, &["wan"], "any"),
            FirewallRule {
                enabled: false,
                ..rule("off", RuleAction::Pass, &["wan"], "any")
            },
            rule("ssh", RuleAction::Pass, &["wan"], "198.51.100.7"),
            rule("floating", RuleAction::Pass, &[], "0.0.0.0/0"),
        ];
        let web = PortForward {
            id: "f1".into(),
            enabled: true,
            zone: "wan".into(),
            protocol: "tcp".into(),
            source: "any".into(),
            port: "443".into(),
            target: "192.0.2.20".into(),
            target_port: "8443".into(),
            description: "web".into(),
        };
        let six = PortForward {
            target: "2001:db8::20".into(),
            ..web.clone()
        };
        assert_eq!(exposure(&zones, &[], &[six])[0].to, "[2001:db8::20]:8443");
        let open = exposure(&zones, &rules, &[web]);
        let ids: Vec<&str> = open.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, vec!["f1", "ssh", "floating"]);
        assert_eq!(open[0].to, "192.0.2.20:8443");
        assert_eq!(open[1].from, "198.51.100.7");
        assert_eq!(open[2].from, "any");
    }
}
