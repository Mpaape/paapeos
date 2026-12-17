//! The lab graph. Only the operator declares links. Observations can add
//! devices and update their health, never infer a cable or a port.

use crate::{config::HostEntry, model::Health, section::SourceOutcome};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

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
            if !seen.insert((ends, &link.label)) {
                return Err(format!("topology.links[{i}] repeats a link"));
            }
        }
        Ok(())
    }
}

/// One device. No inventory notes, access instructions or service URLs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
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
    /// Connections in configuration order.
    pub links: Vec<Link>,
    /// Machine and cluster node provider outcomes, including partial failures.
    pub sources: Vec<SourceOutcome>,
}

impl Topology {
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
