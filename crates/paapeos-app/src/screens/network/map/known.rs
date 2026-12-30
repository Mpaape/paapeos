//! What the sources say of the machines before anything is joined: their names,
//! their addresses, and what one source calls a machine by another name.

use paapeos_core::topology::{Device, Topology};
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};

/// Interfaces of the machine's own inside, whose address nobody dials.
pub(crate) fn inner(interface: &str) -> bool {
    [
        "lo",
        "docker",
        "br-",
        "veth",
        "cni",
        "flannel",
        "virbr",
        "vEthernet",
    ]
    .iter()
    .any(|start| interface.starts_with(start))
}

/// The addresses of each machine, and the machine of each address.
pub(super) struct Addresses<'a> {
    of: BTreeMap<&'a str, Vec<IpAddr>>,
    pub(super) owner: BTreeMap<&'a str, &'a str>,
}

impl<'a> Addresses<'a> {
    fn read(map: &'a Topology, machines: &BTreeMap<&'a str, &'a Device>) -> Addresses<'a> {
        let mut out = Addresses {
            of: BTreeMap::new(),
            owner: BTreeMap::new(),
        };
        for link in &map.links {
            let Some(ip) = link.to.strip_prefix("address:") else {
                continue;
            };
            if !machines.contains_key(link.from.as_str())
                || link.label.as_deref().is_some_and(inner)
            {
                continue;
            }
            out.owner.entry(&link.to).or_insert(&link.from);
            if let Ok(ip) = ip.parse::<IpAddr>() {
                out.of.entry(&link.from).or_default().push(ip);
            }
        }
        out
    }

    /// The one a person would write for `machine`.
    pub(super) fn told(&self, machine: &Device) -> Option<String> {
        let own = || {
            let all = self.of.get(machine.name.as_str())?;
            let four = all.iter().find(|ip| ip.is_ipv4() && !ip.is_loopback());
            Some(four.or_else(|| all.first())?.to_string())
        };
        machine.address.clone().or_else(own)
    }
}

/// A source that calls a machine by its address, as `192.0.2.11:9100`, speaks
/// of the one that holds it: the name it uses, by the machine's own.
fn other_names<'a>(
    machines: &mut BTreeMap<&'a str, &'a Device>,
    addresses: &Addresses<'a>,
) -> BTreeMap<&'a str, &'a Device> {
    let mut out = BTreeMap::new();
    machines.retain(|name, device| {
        let bare = name.parse::<IpAddr>().ok();
        let ip = bare.or_else(|| Some(name.parse::<SocketAddr>().ok()?.ip()));
        let owner = ip.and_then(|ip| addresses.owner.get(format!("address:{ip}").as_str()));
        match owner.filter(|owner| *owner != name) {
            Some(owner) => {
                out.insert(*owner, *device);
                false
            }
            None => true,
        }
    });
    out
}

/// Whether `name` is an address and nothing else, with or without a port.
pub(super) fn only_an_address(name: &str) -> bool {
    name.parse::<IpAddr>().is_ok() || name.parse::<SocketAddr>().is_ok()
}

/// What is known of the machines before anything is joined: each by its name,
/// their addresses, and what a source calls a machine by another name.
pub(super) type Known<'a> = (
    BTreeMap<&'a str, &'a Device>,
    Addresses<'a>,
    BTreeMap<&'a str, &'a Device>,
);

pub(super) fn known(map: &Topology) -> Known<'_> {
    let machines = map.devices.iter();
    let machines = machines.filter(|device| device.kind == "machine");
    let mut machines = machines
        .map(|device| (device.name.as_str(), device))
        .collect();
    let addresses = Addresses::read(map, &machines);
    let others = other_names(&mut machines, &addresses);
    (machines, addresses, others)
}

/// The names the leases know, by address. A lease without one has the address
/// for a name.
pub(super) fn leased(map: &Topology) -> BTreeMap<IpAddr, &str> {
    let leases = map.devices.iter().filter(|device| device.kind == "lease");
    let leases: BTreeMap<&str, &str> = leases
        .filter(|one| !only_an_address(&one.caption))
        .map(|one| (one.name.as_str(), one.caption.as_str()))
        .collect();
    let links = map.links.iter();
    links
        .filter_map(|link| {
            let name = leases.get(link.from.as_str())?;
            Some((link.to.strip_prefix("address:")?.parse().ok()?, *name))
        })
        .collect()
}
