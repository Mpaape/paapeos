//! What is known of the networks, as the screens and the graph read it: no
//! hardware address leaves the detector.

use super::network::{Device, Network, MISSED};
use paapeos_core::detect::fit::Verdict;
use paapeos_core::detect::memory::Found;
use paapeos_core::detect::points::{self, Likely};
use paapeos_core::detect::report::{Answer, Kind, Medium, Neighbour};
use paapeos_core::detect::MacAddr;
use std::net::Ipv4Addr;

/// Everything that is measured.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Detected {
    /// Whether the network is measured at all.
    pub on: bool,
    /// Each network that is.
    pub networks: Vec<SeenNetwork>,
}

/// What is known of one network.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SeenNetwork {
    /// Its addresses, as `192.0.2.0/24`.
    pub prefix: String,
    /// Its meeting points, the one on the side of the gateway first.
    pub points: Vec<SeenPoint>,
    /// Its devices that ever answered, by address.
    pub devices: Vec<SeenDevice>,
    /// What moved, the newest first.
    pub moves: Vec<SeenMove>,
    /// How many machines measure it.
    pub watchers: usize,
    /// When the last round of what is said ended, seconds since 1970, UTC.
    pub measured: Option<u64>,
}

/// A place where branches of the network meet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeenPoint {
    /// The point it is joined to, by its place in the list.
    pub up: Option<usize>,
    /// Whether it is a switch, surely apart from the router.
    pub switch: bool,
}

/// A device that is joined elsewhere than it was.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeenMove {
    /// Its name.
    pub device: String,
    /// When it was seen, seconds since 1970, UTC.
    pub at: u64,
    /// The names of those it is no longer joined at the same point as.
    pub from: Vec<String>,
    /// The names of those it is joined at the same point as now.
    pub to: Vec<String>,
}

/// One device.
#[derive(Debug, Clone, PartialEq)]
pub struct SeenDevice {
    /// Its name: of its machine in the pool, or as it announces itself.
    pub name: Option<String>,
    /// Whether it is a machine of the pool, by that name.
    pub machine: bool,
    /// The address it answers at.
    pub address: Ipv4Addr,
    /// All the addresses it was met at.
    pub addresses: Vec<Ipv4Addr>,
    /// What it is.
    pub kind: Kind,
    /// Whether that is sure, and not only likely.
    pub sure: bool,
    /// How it is joined; none when nothing tells.
    pub medium: Option<Medium>,
    /// Whether it said so itself. Judged from outside it is only likely.
    pub told: bool,
    /// The speed of its own cable, in Mbit/s, as it said.
    pub speed: Option<u32>,
    /// Where it is joined.
    pub place: Place,
    /// Since when it is apart from those it is apart from.
    pub since: Option<u64>,
    /// Whether it answered lately.
    pub present: bool,
    /// When it last answered, seconds since 1970, UTC.
    pub answered: u64,
    /// Whether it is the gateway.
    pub gateway: bool,
}

/// Where a device is joined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// At the point of this number, as the devices named.
    At {
        /// The point.
        point: usize,
        /// The names of those surely at the same point.
        with: Vec<String>,
        /// The names of those surely at another.
        apart: Vec<String>,
    },
    /// On the side of this point; whether at it is not known.
    Near {
        /// The point.
        point: usize,
        /// The names of those surely at another.
        apart: Vec<String>,
        /// How many rounds were pooled.
        rounds: u32,
    },
    /// Not known.
    Unknown(Why),
}

/// Why it is not known where a device is joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// There are not enough rounds yet: how many there are.
    Rounds(u32),
    /// The rounds there are do not tell: how many there are.
    Unclear(u32),
    /// The device does not answer echoes.
    Silent,
    /// It has no cable, or answers as if it had none: it is not timed.
    Air,
    /// No machine measures on its side.
    Side,
    /// The measurements do not agree with each other.
    Misfit,
    /// There are more devices than are placed at once.
    Many,
}

/// Which kind a device is, and whether that is sure.
fn kind(device: &Device, machine: bool, gateway: bool) -> (Kind, bool) {
    if machine {
        return (Kind::Computer, true);
    }
    if gateway {
        return (Kind::Router, true);
    }
    match device.announced.kinds.first() {
        // Many things share files, and many run a console of their own.
        Some(kind @ (Kind::Storage | Kind::Computer)) => (*kind, false),
        Some(kind) => (*kind, true),
        None if device.hardware.is_locally_administered() => (Kind::Portable, false),
        None => (Kind::Unknown, false),
    }
}

/// How many watchers stand on a cable, and so may measure.
fn cables(network: &Network) -> usize {
    let cable = network
        .seen()
        .filter(|one| one.seat.medium == Medium::Cable);
    cable.count()
}

/// Why `device`, which stands at no point, has no place.
fn why(network: &Network, found: &Found, device: &Device) -> Why {
    let hardware = device.hardware;
    let (doubted, since) = network.kept().memory.doubted();
    let rounds = found.rounds.get(&hardware).copied().unwrap_or(0);
    // The times of all, or its own alone, agree with no tree.
    let odd = [found.odd, network.kept().memory.odd()].contains(&Some(hardware));
    if found.misfit || odd {
        Why::Misfit
    } else if doubted.contains(&hardware) {
        Why::Rounds(since)
    } else if found.beyond.contains(&hardware) {
        Why::Many
    } else if rounds > 0 && rounds < paapeos_core::detect::fit::ROUNDS_LEAST {
        Why::Rounds(rounds)
    } else if device.answer == Answer::Slow {
        Why::Air
    } else if rounds > 0 {
        let fit = &found.fit;
        let others = fit.devices.iter().filter(|one| **one != hardware);
        let unseen = |one: &MacAddr| fit.verdict(hardware, *one) == Verdict::Unseen;
        if others.clone().all(unseen) {
            Why::Side
        } else {
            Why::Unclear(rounds)
        }
    } else {
        match device.answer {
            // With one machine nothing is timed.
            Answer::Unknown if cables(network) < 2 => Why::Side,
            Answer::Unknown | Answer::Timed | Answer::Lossy => Why::Rounds(0),
            _ => Why::Silent,
        }
    }
}

/// `network` as the screens read it.
pub(super) fn of(network: &Network, gateway: Neighbour, found: &Found) -> SeenNetwork {
    let kept = network.kept();
    let points = points::of(&found.fit, Some(gateway.hardware));
    let likely = kept.memory.likely();
    let (doubted, _) = kept.memory.doubted();
    let names = |all: Vec<MacAddr>| -> Vec<String> {
        let here = |one: &MacAddr| {
            let known = kept.devices.iter().find(|device| device.hardware == *one);
            known.is_some_and(|device| device.missed < MISSED)
        };
        all.into_iter()
            .filter(|one| here(one) && !doubted.contains(one))
            .map(|one| network.name(one))
            .collect()
    };
    let place = |device: &Device| {
        let hardware = device.hardware;
        let settled = !doubted.contains(&hardware);
        let at = |all: fn(&points::Point) -> &Vec<MacAddr>| {
            let mut points = points.iter().filter(|_| settled);
            points.position(|point| all(point).contains(&hardware))
        };
        let apart = || names(found.fit.all(hardware, Verdict::Apart));
        if let Some(point) = at(|point| &point.joined) {
            Place::At {
                point,
                with: names(found.fit.all(hardware, Verdict::Together)),
                apart: apart(),
            }
        } else if let Some(point) = at(|point| &point.near) {
            Place::Near {
                point,
                apart: apart(),
                rounds: found.rounds.get(&hardware).copied().unwrap_or(0),
            }
        } else {
            Place::Unknown(why(network, found, device))
        }
    };
    let since = |device: &Device| {
        let apart = found.fit.all(device.hardware, Verdict::Apart).into_iter();
        let since = apart.filter_map(|one| kept.memory.since(device.hardware, one));
        since.max()
    };
    let mut devices: Vec<SeenDevice> = kept
        .devices
        .iter()
        .filter_map(|device| {
            let answered = device.answered?;
            let seen = network
                .seen()
                .find(|one| one.seat.hardware == device.hardware);
            let machine = seen.and_then(|one| one.name.clone());
            let own = seen.map(|one| one.seat.medium);
            let own = own.filter(|medium| *medium != Medium::Unknown);
            let outside = likely.get(&device.hardware).map(|likely| match likely {
                Likely::Cable => Medium::Cable,
                Likely::Air => Medium::Air,
            });
            let is_gateway = device.hardware == gateway.hardware;
            let (kind, sure) = kind(device, seen.is_some(), is_gateway);
            Some(SeenDevice {
                machine: machine.is_some(),
                name: machine.or_else(|| device.announced.name.clone()),
                address: network.address(device)?,
                addresses: device.addresses.clone(),
                kind,
                sure,
                medium: own.or(outside),
                told: own.is_some(),
                speed: seen.and_then(|one| one.seat.speed),
                place: place(device),
                since: since(device),
                present: device.missed < MISSED,
                answered,
                gateway: is_gateway,
            })
        })
        .collect();
    devices.sort_by_key(|one| one.address);
    SeenNetwork {
        prefix: kept.prefix.clone(),
        points: points
            .iter()
            .map(|one| SeenPoint {
                up: one.up,
                switch: one.beyond,
            })
            .collect(),
        devices,
        moves: kept
            .memory
            .moves()
            .iter()
            .map(|one| network.told(one))
            .collect(),
        watchers: cables(network),
        measured: (!found.fit.devices.is_empty()).then_some(found.at),
    }
}
