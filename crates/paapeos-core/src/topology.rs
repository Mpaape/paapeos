//! The lab graph. A device can appear in several views. A cable is
//! declared or reported by a neighbour protocol, never guessed from an IP.

use crate::{config::HostEntry, model::Health, section::SourceOutcome};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Which view explains a relationship.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Layer {
    /// Devices, hardware, interfaces and neighbour reports.
    #[default]
    Physical,
    /// Addressing, leases and name resolution.
    Logical,
    /// Hosts, guests, workloads and their instances.
    Compute,
    /// Entry points, services and their backends.
    Applications,
    /// Pools, disks, claims, volumes and consumers.
    Storage,
}

impl Layer {
    /// Views in menu order.
    pub const ALL: [Self; 5] = [
        Self::Physical,
        Self::Logical,
        Self::Compute,
        Self::Applications,
        Self::Storage,
    ];

    /// Stable query parameter and translation suffix.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Physical => "physical",
            Self::Logical => "logical",
            Self::Compute => "compute",
            Self::Applications => "applications",
            Self::Storage => "storage",
        }
    }
}

/// A resource named by its provider. Scope differentiates equal names
/// in different projects. Machines, public names and IPs can join sources.
#[derive(Clone, Debug)]
pub struct Entity {
    /// Neutral resource type.
    pub kind: &'static str,
    /// Parent namespace, project or device.
    pub scope: String,
    /// Local name within the scope.
    pub name: String,
    /// Direct observation when available.
    pub health: Health,
}

impl Entity {
    /// An unobserved state stays unknown.
    pub fn new(kind: &'static str, scope: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            kind,
            scope: scope.into(),
            name: name.into(),
            health: Health::Unknown,
        }
    }

    /// Named machine matching the inventory.
    pub fn host(name: impl Into<String>) -> Self {
        Self::new("machine", "", name)
    }

    /// Attach measured state.
    #[must_use]
    pub fn state(mut self, health: Health) -> Self {
        self.health = health;
        self
    }
}

/// An observed relationship, before the use case resolves identities.
#[derive(Clone, Debug)]
pub struct Relation {
    /// Resource at the first end.
    pub from: Entity,
    /// Resource at the second end.
    pub to: Entity,
    /// Semantic view of this observation.
    pub layer: Layer,
    /// What the provider reports.
    pub label: String,
    /// Local and remote port, when reported.
    pub ports: [Option<String>; 2],
}

impl Relation {
    /// A relationship without port information.
    pub fn new(layer: Layer, from: Entity, to: Entity, label: impl Into<String>) -> Self {
        Self {
            layer,
            from,
            to,
            label: label.into(),
            ports: [None, None],
        }
    }
}

/// Optional inventory wiring in the configuration file.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TopologySettings {
    /// One entry per cable or logical connection, in display order.
    pub links: Vec<Link>,
}

/// An undirected link. List the upstream device first to guide layout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    /// Declared links default to physical.
    #[serde(default)]
    pub layer: Layer,
    /// Absent for declared links. Only the server can supply this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Inventory name at the first end.
    pub from: String,
    /// Inventory name at the second end.
    pub to: String,
    /// Port on the first device.
    #[serde(default)]
    pub from_port: Option<String>,
    /// Port on the second device.
    #[serde(default)]
    pub to_port: Option<String>,
    /// Operator's label, for instance a speed or a VLAN.
    #[serde(default)]
    pub label: Option<String>,
}

impl TopologySettings {
    pub(crate) fn validate(&self, inventory: &[HostEntry]) -> Result<(), String> {
        // Existing inventories did not require unique names.
        if self.links.is_empty() {
            return Ok(());
        }
        let mut names = BTreeSet::new();
        for host in inventory {
            if host.name.trim().is_empty() || !names.insert(&host.name) {
                return Err("topology requires unique, non-empty inventory names".into());
            }
        }
        let mut seen = BTreeSet::new();
        for (i, link) in self.links.iter().enumerate() {
            if link.source.is_some() {
                return Err(format!(
                    "topology.links[{i}].source is reserved for observations"
                ));
            }
            for name in [&link.from, &link.to] {
                if !names.contains(name) {
                    return Err(format!(
                        "topology.links[{i}] references unknown inventory name {name}"
                    ));
                }
            }
            if link.from == link.to {
                return Err(format!("topology.links[{i}] connects a device to itself"));
            }
            let mut ends = [(&link.from, &link.from_port), (&link.to, &link.to_port)];
            ends.sort();
            if !seen.insert((ends, &link.label, link.layer)) {
                return Err(format!("topology.links[{i}] repeats a link"));
            }
        }
        Ok(())
    }
}

/// One device. No inventory notes, access instructions or service URLs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    /// Resource type, for example machine, workload or disk.
    #[serde(default)]
    pub kind: String,
    /// Short display name. The full name remains the stable graph key.
    #[serde(default)]
    pub caption: String,
    /// Where this resource was observed or declared.
    #[serde(default)]
    pub sources: BTreeSet<String>,
    /// Views this device participates in.
    #[serde(default)]
    pub layers: BTreeSet<Layer>,
    /// Exact name shared by the inventory and observations.
    pub name: String,
    /// Inventory address, when declared.
    pub address: Option<String>,
    /// Inventory role or reported cluster roles.
    pub role: Option<String>,
    /// Services placed here by the operator.
    pub runs: Vec<String>,
    /// Worst observed state, unknown without a report.
    pub health: Health,
}

/// A snapshot of the infrastructure graph.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Topology {
    /// Devices in stable name order.
    pub devices: Vec<Device>,
    /// Declared connections followed by observed relations.
    pub links: Vec<Link>,
    /// Provider outcomes, including partial failures.
    pub sources: Vec<SourceOutcome>,
}

impl Topology {
    /// Project the same snapshot into one view, retaining isolated resources.
    pub fn select(&mut self, layer: Layer) {
        self.links.retain(|link| link.layer == layer);
        self.devices.retain(|d| d.layers.contains(&layer));
    }

    /// Keep a device and its direct neighbours, including all their links
    /// to that device. Returns false without changing an unknown selection.
    pub fn focus(&mut self, name: &str) -> bool {
        if !self.devices.iter().any(|d| d.name == name) {
            return false;
        }
        self.links.retain(|l| l.from == name || l.to == name);
        let mut keep = BTreeSet::from([name]);
        for link in &self.links {
            keep.insert(&link.from);
            keep.insert(&link.to);
        }
        self.devices.retain(|d| keep.contains(d.name.as_str()));
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::config::Config;

    #[test]
    fn wiring_is_optional_and_resolves_both_ends() {
        let inventory = "[[inventory]]\nname='a'\n[[inventory]]\nname='b'\n";
        let link = "[[topology.links]]\nfrom='a'\nto='b'\n";
        let parse = |text: &str| Config::from_toml(&format!("{inventory}{text}"));
        assert!(parse("").is_ok());
        assert!(parse(link).is_ok());
        for invalid in [
            "from='a'\nto='missing'",
            "from='a'\nto='a'",
            "from='b'\nto='a'",
            "from='a'\nto='b'\nporrt='1'",
        ] {
            assert!(parse(&format!("{link}[[topology.links]]\n{invalid}")).is_err());
        }
        assert!(parse(&format!("{link}{link}from_port='2'")).is_ok());
        assert!(parse(&format!("{link}[[inventory]]\nname='a'")).is_err());
    }
}
