//! What the network measured of itself, on the map (ADR 94): the points where
//! its branches meet, the devices that nobody declared, and the sentences that
//! say how sure each place is.
//!
//! A cable that somebody declared stays on the drawing while the measurement
//! does not contradict it. Then the drawing follows the measurement, and the
//! list says so.

use super::super::super::Texts;
use super::{Addresses, Fact};
use crate::detect::{Detected, Place, SeenDevice, SeenMove, SeenNetwork, Why};
use paapeos_core::detect::report::{Kind, Medium};
use paapeos_core::model::time;
use paapeos_core::presentation::figure::{Join, Spot, What};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Cell, Column};
use paapeos_core::topology::{Device, Link};
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

/// For how long the map says that something moved, in seconds.
const MOVED_WITHIN: u64 = 7 * 86_400;
/// How many rounds make a network known.
const ROUNDS: u32 = 6;
/// How many rounds there are before anything is said.
const ROUNDS_LEAST: u32 = 3;

/// The id of the gateway, when no machine and no service is it.
const GATEWAY: &str = "net:gateway";

/// One network and its devices, each with what the map calls it.
struct One<'a> {
    network: &'a SeenNetwork,
    at: usize,
    /// The machine each device is, by the place of the device.
    machines: Vec<Option<&'a str>>,
}

/// Everything that was measured, beside what the map knows already.
pub(super) struct Seen<'a> {
    networks: Vec<One<'a>>,
    /// Names that the leases know, by address.
    leases: BTreeMap<IpAddr, &'a str>,
}

/// What the measurement says of the cables that were declared, by the machine
/// at their lower end.
#[derive(Debug, Default)]
pub(super) struct Notes {
    /// Those it agrees with.
    pub confirmed: BTreeSet<String>,
    /// Those it contradicts, and since when.
    pub contradicted: BTreeMap<String, Option<u64>>,
}

/// The id of a point.
fn point(network: usize, point: usize) -> String {
    format!("net:point-{network}-{point}")
}

impl<'a> Seen<'a> {
    pub(super) fn read(
        detected: &'a Detected,
        machines: &BTreeMap<&'a str, &'a Device>,
        addresses: &Addresses<'a>,
        leases: BTreeMap<IpAddr, &'a str>,
    ) -> Seen<'a> {
        let machine = |device: &'a SeenDevice| -> Option<&'a str> {
            let named = device.name.as_deref().filter(|_| device.machine);
            let named = named.and_then(|name| machines.get_key_value(name));
            named.map(|(name, _)| *name).or_else(|| {
                let mut held = device.addresses.iter().map(|at| format!("address:{at}"));
                held.find_map(|at| addresses.owner.get(at.as_str()).copied())
            })
        };
        let networks = detected.networks.iter().enumerate();
        Seen {
            networks: networks
                .map(|(at, network)| One {
                    network,
                    at,
                    machines: network.devices.iter().map(machine).collect(),
                })
                .collect(),
            leases,
        }
    }

    /// Whether any device answered.
    pub(super) fn any(&self) -> bool {
        let mut all = self.networks.iter();
        all.any(|one| one.network.devices.iter().any(|device| device.present))
    }

    fn devices(&self) -> impl Iterator<Item = (&One<'a>, &'a SeenDevice, Option<&'a str>)> {
        self.networks.iter().flat_map(|one| {
            let devices = one.network.devices.iter().zip(&one.machines);
            devices.map(move |(device, machine)| (one, device, *machine))
        })
    }

    /// What a device is called.
    fn name(&self, device: &SeenDevice) -> String {
        let leased = || {
            let leased = self.leases.get(&IpAddr::V4(device.address))?;
            Some((*leased).to_string())
        };
        let own = device.name.clone().or_else(leased);
        own.unwrap_or_else(|| device.address.to_string())
    }

    /// What a device is called in the list: the router by what it is, when
    /// nothing tells its name.
    fn called(&self, tx: &Texts<'_>, device: &SeenDevice) -> String {
        let name = self.name(device);
        if device.gateway && name == device.address.to_string() {
            tx.t("map.what.router")
        } else {
            name
        }
    }

    /// The names of `all`, devices of `network`, each as the list calls it.
    fn list(&self, tx: &Texts<'_>, network: &SeenNetwork, all: &[String]) -> String {
        let one = |name: &String| {
            let mut devices = network.devices.iter();
            // One without a name is told by its address.
            let device = devices.find(|one| one.name.is_none() && one.address.to_string() == *name);
            device.map_or_else(|| name.clone(), |device| self.called(tx, device))
        };
        all.iter().map(one).collect::<Vec<_>>().join(", ")
    }

    /// The machine that is the gateway, when it is one that is known.
    pub(super) fn gateway_machine(&self) -> Option<&'a str> {
        let mut all = self.devices().filter(|(_, device, _)| device.gateway);
        all.find_map(|(.., machine)| machine)
    }

    /// The gateway itself, for a map that knows no router.
    pub(super) fn gateway(&self, what: String) -> Option<Spot> {
        let mut all = self.devices();
        let (_, device, _) = all.find(|(_, one, _)| one.gateway && one.present)?;
        let named = self.name(device);
        let mut spot = plain(GATEWAY, named, What::Router);
        spot.address = Some(device.address.to_string());
        // Called by what it is, when nothing tells its name.
        if spot.name == device.address.to_string() {
            spot.name = what;
        }
        Some(spot)
    }

    /// The points of every network, each after the one it hangs from; the
    /// first of a network hangs from `root`. Its line is measured only when
    /// the gateway is surely at it: the gateway is a device on a branch of the
    /// point, never the point.
    pub(super) fn points(&self, root: &str, names: [&str; 2]) -> Vec<Spot> {
        let [meeting, switch] = names;
        let mut out = Vec::new();
        for one in &self.networks {
            let gateway = one.network.devices.iter().find(|device| device.gateway);
            let there = gateway.is_some_and(
                |device| matches!(device.place, Place::At { point: 0, .. } if device.present),
            );
            for (at, seen) in one.network.points.iter().enumerate() {
                let (name, what) = if seen.switch {
                    (switch, What::Switch)
                } else {
                    (meeting, What::Point)
                };
                let mut spot = plain(&point(one.at, at), name.to_string(), what);
                spot.to = Some(match seen.up {
                    Some(up) => point(one.at, up),
                    None => root.to_string(),
                });
                spot.by = (seen.up.is_some() || there).then_some(Join::Measured);
                out.push(spot);
            }
        }
        out
    }

    /// Where a device hangs, and whether that is sure.
    fn hangs(one: &One<'_>, device: &SeenDevice) -> Option<(String, bool)> {
        match &device.place {
            _ if !device.present => None,
            Place::At { point: at, .. } => Some((point(one.at, *at), true)),
            Place::Near { point: at, .. } => Some((point(one.at, *at), false)),
            Place::Unknown(_) => None,
        }
    }

    /// Where `machine` was measured to be joined, whether that is sure, and
    /// the speed of its own cable.
    pub(super) fn machine(&self, machine: &str) -> Option<(String, bool, Option<String>)> {
        let mut all = self.devices();
        let (one, device, _) = all.find(|(.., own)| *own == Some(machine))?;
        let (point, sure) = Seen::hangs(one, device)?;
        Some((point, sure, device.speed.map(speed)))
    }

    /// The devices no source knows as a machine, that were placed.
    pub(super) fn others(&self) -> Vec<Spot> {
        let others = self
            .devices()
            .filter(|(_, device, machine)| machine.is_none() && !device.gateway);
        others
            .filter_map(|(one, device, _)| {
                let (to, sure) = Seen::hangs(one, device)?;
                let id = format!("seen:{}", device.address);
                let mut spot = plain(&id, self.name(device), what(device.kind));
                spot.to = Some(to);
                spot.by = sure.then_some(Join::Measured);
                spot.address = Some(device.address.to_string());
                Some(spot)
            })
            .collect()
    }

    /// How many devices are there and stand nowhere on the drawing.
    pub(super) fn loose(&self) -> usize {
        let others = self
            .devices()
            .filter(|(_, device, machine)| machine.is_none() && !device.gateway && device.present);
        others
            .filter(|(one, device, _)| Seen::hangs(one, device).is_none())
            .count()
    }

    /// Compares each declared cable with what was measured: the machines that
    /// were declared at one place and are measured at another than most of
    /// the others there, and those the measurement agrees with.
    pub(super) fn compare(&self, links: &[Link]) -> Notes {
        let mut at: BTreeMap<&str, &str> = BTreeMap::new();
        let mut points: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        let mut since: BTreeMap<&str, Option<u64>> = BTreeMap::new();
        for (one, device, machine) in self.devices() {
            if let (Place::At { point, .. }, Some(machine)) = (&device.place, machine) {
                points.insert(machine, (one.at, *point));
                since.insert(machine, device.since);
            }
        }
        for link in links.iter().filter(|link| link.source.is_none()) {
            at.insert(link.to.as_str(), link.from.as_str());
        }
        let mut out = Notes::default();
        for (machine, upper) in &at {
            let Some(own) = points.get(machine) else {
                continue;
            };
            let others = at
                .iter()
                .filter(|(other, up)| *up == upper && *other != machine);
            let others: Vec<bool> = others
                .filter_map(|(other, _)| Some(points.get(other)? == own))
                .collect();
            let same = others.iter().filter(|same| **same).count();
            if others.len() > 2 * same {
                let when = since.get(machine).copied().flatten();
                out.contradicted.insert((*machine).to_string(), when);
            } else if same == others.len() && same > 0 {
                out.confirmed.insert((*machine).to_string());
            }
        }
        out
    }
}

fn plain(id: &str, name: String, what: What) -> Spot {
    Spot {
        id: id.to_string(),
        name,
        what,
        to: None,
        by: None,
        label: None,
        address: None,
        count: None,
        state: None,
        runs: Vec::new(),
        target: None,
    }
}

fn what(kind: Kind) -> What {
    match kind {
        Kind::Router => What::Router,
        Kind::Printer => What::Printer,
        Kind::Media => What::Media,
        Kind::Phone | Kind::Portable => What::Phone,
        Kind::Console => What::Console,
        Kind::Storage => What::Storage,
        _ => What::Machine,
    }
}

/// `1 Gb/s`, from Mbit/s.
fn speed(megabits: u32) -> String {
    if megabits >= 1000 {
        let whole = megabits / 1000;
        match megabits % 1000 / 100 {
            0 => format!("{whole} Gb/s"),
            tenths => format!("{whole}.{tenths} Gb/s"),
        }
    } else {
        format!("{megabits} Mb/s")
    }
}

fn when(unix: u64) -> String {
    format::timestamp(&time::rfc3339(unix))
}

fn kind_word(tx: &Texts<'_>, device: &SeenDevice) -> String {
    let word = tx.t(match device.kind {
        Kind::Router => "map.what.router",
        Kind::Printer => "map.what.printer",
        Kind::Media => "map.what.media",
        Kind::Phone => "map.what.phone",
        Kind::Console => "map.what.console",
        Kind::Storage => "map.what.storage",
        Kind::Computer => "map.what.computer",
        Kind::Portable => "map.what.portable",
        _ => return tx.t("map.by.unknown"),
    });
    if device.sure {
        word
    } else {
        tx.t("map.likely").replace("{what}", &word)
    }
}

/// How a device is joined: what it says of itself, or what its answers make
/// likely.
fn medium(tx: &Texts<'_>, device: &SeenDevice) -> Cell {
    Cell::text(match (device.medium, device.told) {
        (Some(Medium::Cable), true) => {
            let cable = tx.t("map.by.cable");
            match device.speed {
                Some(own) => format!("{cable} \u{b7} {}", speed(own)),
                None => cable,
            }
        }
        (Some(Medium::Air), true) => tx.t("map.by.wireless"),
        (Some(Medium::Cable), false) => tx.t("map.likely.cable"),
        (Some(Medium::Air), false) => tx.t("map.likely.radio"),
        _ => return Cell::Empty,
    })
}

/// Whether the place of a device is known, in a word. What a row says last is
/// all that is seen of it until it is opened.
fn known(tx: &Texts<'_>, device: &SeenDevice) -> String {
    tx.t(match &device.place {
        _ if !device.present => "figure.part_silent",
        Place::At { with, apart, .. } if !with.is_empty() || !apart.is_empty() => "map.by.measured",
        _ => "map.by.unknown",
    })
}

/// Where a device is joined, in a sentence, with the reason when it is not
/// known.
fn place(tx: &Texts<'_>, seen: &Seen<'_>, network: &SeenNetwork, device: &SeenDevice) -> String {
    if !device.present {
        return tx.t("map.absent").replace("{when}", &when(device.answered));
    }
    let of = |key: &str, names: &[String]| {
        let text = tx.t(key);
        text.replace("{names}", &seen.list(tx, network, names))
    };
    // When it was measured is said once, after all that was.
    let dated = |said: String| {
        let measured = network.measured.map(when).unwrap_or_default();
        let dated = tx.t("map.measured.when").replace("{when}", &measured);
        format!("{said} {dated}")
    };
    let unclear = |rounds: u32| {
        if rounds < ROUNDS {
            let text = tx.t("map.unknown.unsure");
            let needed = if rounds < ROUNDS_LEAST {
                ROUNDS_LEAST
            } else {
                ROUNDS
            };
            text.replace("{count}", &rounds.to_string())
                .replace("{needed}", &needed.to_string())
        } else {
            let text = tx.t("map.unknown.unclear");
            text.replace("{count}", &rounds.to_string())
        }
    };
    let why = match &device.place {
        Place::At { with, apart, .. } => {
            let mut said = Vec::new();
            if !with.is_empty() {
                said.push(of("map.measured.same", with));
            }
            if !apart.is_empty() {
                said.push(of("map.measured.apart", apart));
            }
            if said.is_empty() {
                return unclear(ROUNDS);
            }
            return dated(said.join(" "));
        }
        Place::Near { apart, .. } if !apart.is_empty() => {
            return dated(of("map.measured.apart", apart));
        }
        Place::Near { rounds, .. } => return unclear(*rounds),
        Place::Unknown(why) => *why,
    };
    match why {
        Why::Rounds(rounds) | Why::Unclear(rounds) => unclear(rounds),
        Why::Silent => tx.t("map.unknown.silent"),
        Why::Air => tx.t("map.unknown.air"),
        Why::Side => tx.t("map.unknown.side"),
        Why::Misfit => tx.t("map.unknown.misfit"),
        Why::Many => tx.t("map.unknown.many"),
    }
}

fn moved(tx: &Texts<'_>, seen: &Seen<'_>, network: &SeenNetwork, one: &SeenMove) -> Vec<Cell> {
    let list = |all: &[String]| {
        if all.is_empty() {
            Cell::Empty
        } else {
            Cell::text(seen.list(tx, network, all))
        }
    };
    vec![
        list(std::slice::from_ref(&one.device)),
        list(&one.from),
        list(&one.to),
        Cell::text(when(one.at)),
    ]
}

/// How many devices answer, for the head of the map.
pub(super) fn fact(tx: &Texts<'_>, detected: &Detected) -> Option<Fact> {
    let devices = detected.networks.iter().flat_map(|one| &one.devices);
    let present = devices.filter(|one| one.present).count();
    (present > 0).then(|| Fact {
        value: present.to_string(),
        label: tx.t("map.present"),
    })
}

/// The blocks under the list: what moved lately, then every device that was
/// found with how it is joined, the limit of what is said always beside it.
pub(super) fn blocks(tx: &Texts<'_>, seen: &Seen<'_>, now: u64) -> Vec<Block> {
    let columns = |keys: &[&str]| keys.iter().map(|key| Column::text(tx.t(key))).collect();
    let mut out = Vec::new();
    let moves: Vec<Vec<Cell>> = seen
        .networks
        .iter()
        .flat_map(|one| one.network.moves.iter().map(move |it| (one.network, it)))
        .filter(|(_, one)| now.saturating_sub(one.at) <= MOVED_WITHIN)
        .map(|(network, one)| moved(tx, seen, network, one))
        .collect();
    if !moves.is_empty() {
        out.push(Block::Table {
            title: tx.t("map.moved"),
            note: None,
            columns: columns(&[
                "infra.name",
                "map.moved.from",
                "map.moved.to",
                "map.moved.when",
            ]),
            rows: moves,
        });
    }
    let several = seen.networks.len() > 1;
    for one in &seen.networks {
        let network = one.network;
        if network.devices.is_empty() {
            continue;
        }
        let row = |device: &SeenDevice| {
            vec![
                Cell::text(seen.called(tx, device)),
                Cell::text(kind_word(tx, device)),
                Cell::code(device.address.to_string()),
                medium(tx, device),
                Cell::text(place(tx, seen, network, device)),
                Cell::text(known(tx, device)),
            ]
        };
        let mut note = vec![tx.t("map.measured.same.limit")];
        note.push(match network.watchers {
            0 | 1 => tx.t("map.measure.few"),
            _ => tx.count("map.measure.how", network.watchers as u64),
        });
        let title = tx.t("map.found");
        // Those that are gone after those that are there.
        let (here, gone): (Vec<_>, Vec<_>) = network.devices.iter().partition(|one| one.present);
        out.push(Block::Table {
            title: if several {
                format!("{title} \u{b7} {}", network.prefix)
            } else {
                title
            },
            note: Some(note.join(" ")),
            columns: columns(&[
                "infra.name",
                "map.what",
                "network.address",
                "map.by",
                "map.joined",
                "map.place",
            ]),
            rows: here.into_iter().chain(gone).map(row).collect(),
        });
    }
    out
}

/// What the measurement says of a cable that was declared.
pub(super) fn declared(tx: &Texts<'_>, notes: &Notes, machine: &str) -> Option<String> {
    if notes.confirmed.contains(machine) {
        return Some(tx.t("map.declared.confirmed"));
    }
    let since = notes.contradicted.get(machine)?.map(when);
    let text = tx.t("map.declared.contradicted");
    Some(text.replace("{when}", &since.unwrap_or_default()))
}
