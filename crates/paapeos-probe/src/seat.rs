//! Where this machine stands: the interface its default route goes through.

use crate::table::neighbours;
use netdev::prelude::InterfaceType;
use paapeos_core::detect::report::{real, Look, Medium, Seat};
use std::net::{IpAddr, Ipv4Addr};

/// What a virtual computer calls itself. The names are those the makers of
/// virtual machines write in the firmware's tables.
const VIRTUAL: [&str; 9] = [
    "virtual machine",
    "virtualbox",
    "vmware",
    "kvm",
    "qemu",
    "bochs",
    "standard pc",
    "hvm domu",
    "parallels",
];

pub(crate) fn look(server: Option<&[IpAddr]>) -> Look {
    seat(server).unwrap_or_default()
}

fn seat(server: Option<&[IpAddr]>) -> Option<Look> {
    let interface = netdev::get_default_interface().ok()?;
    let device = interface.gateway.as_ref()?;
    let gateway = *device.ipv4.first()?;
    let network = interface.ipv4.iter().find(|one| one.contains(&gateway))?;
    let mut seat = Seat {
        address: network.addr(),
        prefix: network.prefix_len(),
        hardware: interface.mac_addr?,
        gateway,
        gateway_hardware: device.mac_addr,
        medium: medium(&interface.name, interface.if_type),
        speed: interface
            .transmit_speed
            .and_then(|speed| u32::try_from(speed / 1_000_000).ok())
            .filter(|speed| *speed > 0),
        inside: inside(&interface.name, interface.index),
        beside_server: false,
    };
    let met = neighbours(&seat);
    // An address of this network that nobody here answers at is another
    // network's, behind a tunnel.
    let here = |at: Ipv4Addr| {
        at.is_loopback() || at == seat.address || met.iter().any(|one| one.address == at)
    };
    seat.beside_server = server.is_none_or(|all| {
        all.iter().any(|at| match at {
            IpAddr::V4(at) => here(*at),
            IpAddr::V6(at) => at.is_loopback(),
        })
    });
    if !real(seat.gateway_hardware) {
        let gateway = met.iter().find(|one| one.address == seat.gateway)?;
        seat.gateway_hardware = gateway.hardware;
    }
    Some(Look {
        seat: Some(seat),
        neighbours: met,
    })
}

fn medium(name: &str, kind: InterfaceType) -> Medium {
    match kind {
        InterfaceType::Wireless80211 => Medium::Air,
        InterfaceType::Ethernet
        | InterfaceType::FastEthernetT
        | InterfaceType::FastEthernetFx
        | InterfaceType::GigabitEthernet => bridged(name).unwrap_or(Medium::Cable),
        _ => Medium::Unknown,
    }
}

/// What the interfaces behind a bridge or a bond are: without a cable when one
/// of them has none.
#[cfg(target_os = "linux")]
fn bridged(name: &str) -> Option<Medium> {
    let class = std::path::Path::new("/sys/class/net");
    let parts = std::fs::read_dir(class.join(name)).ok()?;
    let air = parts
        .flatten()
        .filter_map(|one| {
            Some(
                one.file_name()
                    .to_str()?
                    .strip_prefix("lower_")?
                    .to_string(),
            )
        })
        .any(|lower| class.join(lower).join("phy80211").exists());
    air.then_some(Medium::Air)
}

#[cfg(windows)]
fn bridged(_: &str) -> Option<Medium> {
    None
}

/// Whether what is seen from here is not the network: a virtual machine, or a
/// container with a network of its own.
fn inside(name: &str, index: u32) -> bool {
    virtual_computer() || contained(name, index)
}

fn virtual_computer() -> bool {
    let called = [sysinfo::Product::name(), sysinfo::Product::vendor_name()];
    let mut called = called.into_iter().flatten().map(|one| one.to_lowercase());
    called.any(|name| VIRTUAL.iter().any(|one| name.contains(one))) || hypervisor()
}

/// Whether the processor says that it runs under a hypervisor.
#[cfg(target_os = "linux")]
fn hypervisor() -> bool {
    let told = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let flags = told.lines().find(|line| line.starts_with("flags"));
    flags.is_some_and(|line| line.split_whitespace().any(|flag| flag == "hypervisor"))
}

#[cfg(windows)]
fn hypervisor() -> bool {
    false
}

/// Whether the interface is one end of a pair whose other end is elsewhere: a
/// container's.
#[cfg(target_os = "linux")]
fn contained(name: &str, index: u32) -> bool {
    let class = std::path::Path::new("/sys/class/net");
    let number = |at: std::path::PathBuf| -> Option<u32> {
        std::fs::read_to_string(at).ok()?.trim().parse().ok()
    };
    let Some(other) = number(class.join(name).join("iflink")).filter(|other| *other != index)
    else {
        return false;
    };
    let mut here = std::fs::read_dir(class).into_iter().flatten().flatten();
    !here.any(|one| number(one.path().join("ifindex")) == Some(other))
}

#[cfg(windows)]
fn contained(_: &str, _: u32) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_at_this_computer_is_one_a_server_takes() {
        let report = paapeos_core::detect::report::NetworkReport {
            look: Some(look(None)),
            result: None,
        };
        // A computer without a network has no seat, and says so.
        assert_eq!(report.validate(), Ok(()), "{report:?}");
        let look = report.look.unwrap_or_default();
        assert!(look.seat.is_none_or(|seat| seat.beside_server));
    }

    #[test]
    fn an_interface_without_a_cable_is_no_cable() {
        assert_eq!(medium("none", InterfaceType::Wireless80211), Medium::Air);
        assert_eq!(medium("none", InterfaceType::Ethernet), Medium::Cable);
        assert_eq!(medium("none", InterfaceType::Tunnel), Medium::Unknown);
    }
}
