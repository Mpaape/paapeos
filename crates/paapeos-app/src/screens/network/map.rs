//! The map of the network (ADR 92): the machines and the services paapeOS
//! already knows, each where it is joined, and what is missing for the rest.
//!
//! A cable is one that was declared or that a neighbour reported. A machine
//! that nobody said how it is joined hangs from the router, or from the
//! network itself, by a line that says so: nothing is guessed.

use super::super::Texts;
use paapeos_core::model::{App, Health, Module};
use paapeos_core::presentation::figure::{Figure, Join, Run, Spot, What, SPOTS_MAX};
use paapeos_core::presentation::ui::{
    Block, Card, CardStyle, Cell, Column, Fact, Screen, Target, Tone,
};
use paapeos_core::service::{Capability, ServiceStatus};
use paapeos_core::settings::SettingsPart;
use paapeos_core::shell::launcher::is_folder;
use paapeos_core::topology::{Device, Layer, Link, Topology};
use paapeos_core::whereabouts::short;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::{IpAddr, SocketAddr};

/// The ids of what is on the map and is no machine.
const OUTSIDE: &str = "net:outside";
const NETWORK: &str = "net:network";
const DEVICES: &str = "net:devices";

/// How a cable is told in the configuration.
const CABLE: &str = "[[topology.links]]\nfrom = \"router\"\nto = \"server\"\nlabel = \"1 Gb\"";

/// What the map is drawn from.
pub struct Sources<'a> {
    /// Everything that was declared or observed.
    pub topology: &'a Topology,
    /// The services of the registry, with their state.
    pub services: &'a [ServiceStatus],
    /// The links, with their state.
    pub links: &'a [App],
    /// The machines whose own screen can be opened.
    pub measured: &'a BTreeSet<String>,
    /// Whether the reader may enrol a machine here.
    pub enrols: bool,
    /// Whether the reader may see the services of the settings.
    pub settings: bool,
}

/// The map, and what it could not place.
#[derive(Debug, Default)]
struct Map {
    spots: Vec<Spot>,
    machines: usize,
    answering: usize,
    /// Machines that nobody said how they are joined.
    loose: usize,
    /// Services that nobody said where they run, and how each is.
    homeless: Vec<(Health, String)>,
    /// How each link that has a machine is.
    links: Vec<Health>,
    router: bool,
}

/// What the operator wrote a machine is for, in the languages of the
/// interface.
fn what_of(role: Option<&str>) -> What {
    let role = role.unwrap_or_default().to_lowercase();
    let words: Vec<&str> = role
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let any = |all: &[&str]| words.iter().any(|word| all.contains(word));
    if any(&[
        "router",
        "roteador",
        "enrutador",
        "gateway",
        "firewall",
        "modem",
    ]) {
        What::Router
    } else if any(&["switch", "comutador", "conmutador"]) {
        What::Switch
    } else if any(&["wifi", "wireless", "ap", "mesh"]) || role.contains("access point") {
        What::Wireless
    } else if any(&["nas", "storage", "armazenamento", "almacenamiento"]) {
        What::Storage
    } else {
        What::Machine
    }
}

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
struct Addresses<'a> {
    of: BTreeMap<&'a str, Vec<IpAddr>>,
    owner: BTreeMap<&'a str, &'a str>,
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
    fn told(&self, machine: &Device) -> Option<String> {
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

/// The machines of `found` that are on the map.
fn on_the_map<'a>(found: &[String], machines: &BTreeMap<&'a str, &'a Device>) -> Vec<&'a str> {
    let known = |name: &String| machines.get_key_value(name.as_str());
    let own = found.iter().filter_map(known);
    own.map(|(name, _)| *name).collect()
}

/// The links that have a machine, each with those it is on. One that is a
/// service of the registry is told by the service.
fn links<'a>(
    src: &'a Sources<'_>,
    machines: &BTreeMap<&'a str, &'a Device>,
) -> Vec<(&'a App, Vec<&'a str>)> {
    let services = src.services.iter();
    let told: BTreeSet<&str> = services
        .flat_map(|one| {
            let url = one.service.url.as_deref();
            [one.found.address(url), url]
        })
        .flatten()
        .map(|url| url.trim_end_matches('/'))
        .collect();
    let is_told = |app: &App| {
        let at = [app.found.address(Some(&app.url)), Some(app.url.as_str())];
        let mut at = at.into_iter().flatten();
        let mut names = src.services.iter().map(|one| &one.service.name);
        at.any(|at| told.contains(at.trim_end_matches('/')))
            || names.any(|name| name.eq_ignore_ascii_case(&app.name))
    };
    let own = src.links.iter().filter(|app| !is_told(app));
    own.map(|app| (app, on_the_map(&app.found.machines, machines)))
        .filter(|(_, homes)| !homes.is_empty())
        .collect()
}

/// The machines each service of the registry runs on: those it was found on,
/// else the one its operator said, else the one that holds the address it
/// answers at.
fn homes<'a>(
    src: &'a Sources<'_>,
    machines: &BTreeMap<&'a str, &'a Device>,
    addresses: &Addresses<'a>,
) -> BTreeMap<&'a str, Vec<&'a str>> {
    let map = src.topology;
    let to = |from: &str| {
        let from = from.to_string();
        map.links
            .iter()
            .filter(move |link| link.from == from)
            .map(|link| link.to.as_str())
    };
    let mut out = BTreeMap::new();
    for one in src.services {
        let service = &one.service;
        let found = on_the_map(&one.found.machines, machines);
        if !found.is_empty() {
            out.insert(service.id.as_str(), found);
            continue;
        }
        let said = service.runs_on.as_deref();
        if let Some((machine, _)) = said.and_then(|said| machines.get_key_value(said)) {
            out.insert(service.id.as_str(), vec![*machine]);
            continue;
        }
        // Its endpoint, and what the name of it resolves to.
        let ends = map.links.iter().filter(|link| {
            link.source.as_deref() == Some(service.id.as_str())
                && link.from.starts_with("registered:")
                && link.label.as_deref() == Some("endpoint")
        });
        let held = ends
            .flat_map(|end| std::iter::once(end.to.as_str()).chain(to(&end.to)))
            .find_map(|at| addresses.owner.get(at));
        if let Some(machine) = held {
            out.insert(service.id.as_str(), vec![*machine]);
        }
    }
    out
}

/// Whether what the operator wrote of a link says it has no cable.
fn wireless(label: Option<&str>) -> bool {
    let label = label.unwrap_or_default().to_lowercase();
    ["wi-fi", "wifi", "wireless", "sem fio", "inalámbric", "ghz"]
        .iter()
        .any(|word| label.contains(word))
}

/// What needs somebody first, then by name.
fn by_need(state: Option<Health>) -> u8 {
    match state {
        Some(Health::Down) => 0,
        Some(Health::Degraded) => 1,
        _ => 2,
    }
}

fn said(health: Health) -> Option<Health> {
    (health != Health::Up).then_some(health)
}

struct Builder<'a> {
    machines: BTreeMap<&'a str, &'a Device>,
    cables: BTreeMap<&'a str, Vec<(&'a str, &'a Link)>>,
    addresses: Addresses<'a>,
    runs: BTreeMap<&'a str, Vec<Run>>,
    measured: &'a BTreeSet<String>,
    /// What a source calls a machine, when it is not its name.
    others: BTreeMap<&'a str, &'a Device>,
    out: Map,
    seen: BTreeSet<&'a str>,
}

impl<'a> Builder<'a> {
    fn spot(&self, machine: &'a Device, what: What) -> Spot {
        let name = machine.name.as_str();
        let other = self.others.get(name);
        let measured = [Some(name), other.map(|one| one.name.as_str())]
            .into_iter()
            .flatten()
            .find(|name| self.measured.contains(*name));
        Spot {
            id: name.to_string(),
            // One known by an address and a port alone is called by the address.
            name: name
                .parse::<SocketAddr>()
                .map_or_else(|_| machine.caption.clone(), |at| at.ip().to_string()),
            what,
            to: None,
            by: None,
            label: None,
            address: self.addresses.told(machine),
            count: None,
            state: said(self.health(machine)),
            runs: self.runs.get(name).cloned().unwrap_or_default(),
            target: measured.map(|name| Target::Machine {
                machine: name.to_string(),
                measure: None,
            }),
        }
    }

    /// Its state, of what every source says of it.
    fn health(&self, machine: &Device) -> Health {
        match self.others.get(machine.name.as_str()) {
            Some(other) if machine.health == Health::Unknown => other.health,
            Some(other) if other.health != Health::Unknown => machine.health.worst(other.health),
            _ => machine.health,
        }
    }

    /// `first` and all that its cables reach, from the outside in, each after
    /// what it is joined to.
    fn reach(&mut self, first: &'a str, to: Option<&str>) {
        if !self.seen.insert(first) {
            return;
        }
        let mut queue = VecDeque::from([(first, to.map(str::to_string), None)]);
        while let Some((name, to, cable)) = queue.pop_front() {
            let machine = self.machines[name];
            let mut spot = self.spot(machine, what_of(machine.role.as_deref()));
            spot.to = to;
            if let Some((cable, from)) = cable {
                let link: &Link = cable;
                let air = wireless(link.label.as_deref()) || from == What::Wireless;
                spot.by = Some(if air { Join::Wireless } else { Join::Cable });
                spot.label = link.label.clone().filter(|_| link.source.is_none());
            }
            let what = spot.what;
            self.out.spots.push(spot);
            for (next, link) in self.cables.get(name).cloned().unwrap_or_default() {
                if self.seen.insert(next) {
                    queue.push_back((next, Some(name.to_string()), Some((link, what))));
                }
            }
        }
    }
}

/// Whether `name` is an address and nothing else, with or without a port.
fn only_an_address(name: &str) -> bool {
    name.parse::<IpAddr>().is_ok() || name.parse::<SocketAddr>().is_ok()
}

/// The tree of the network. `names` are what the three that are no machine
/// are called: the internet, the network itself, the other devices.
fn build(src: &Sources<'_>, names: [String; 3]) -> Map {
    let [internet, network, others] = names;
    let map = src.topology;
    let mut machines: BTreeMap<&str, &Device> = map
        .devices
        .iter()
        .filter(|device| device.kind == "machine")
        .map(|device| (device.name.as_str(), device))
        .collect();
    let addresses = Addresses::read(map, &machines);
    let others_of = other_names(&mut machines, &addresses);
    let mut cables: BTreeMap<&str, Vec<(&str, &Link)>> = BTreeMap::new();
    let mut below = BTreeSet::new();
    for link in &map.links {
        let (from, to) = (link.from.as_str(), link.to.as_str());
        let both = machines.contains_key(from) && machines.contains_key(to);
        if link.layer == Layer::Physical && both {
            cables.entry(from).or_default().push((to, link));
            cables.entry(to).or_default().push((from, link));
            below.insert(to);
        }
    }
    let homes = homes(src, &machines, &addresses);
    let mut runs: BTreeMap<&str, Vec<Run>> = BTreeMap::new();
    let mut homeless: Vec<&ServiceStatus> = Vec::new();
    let mut gate = None;
    for one in src.services {
        let service = &one.service;
        // A shared folder is no program.
        if is_folder(&service.capabilities) {
            continue;
        }
        let homes = homes.get(service.id.as_str());
        let homes = homes.map_or(&[][..], Vec::as_slice);
        if service.capabilities.contains(&Capability::Firewall) && gate.is_none() {
            gate = Some((one, homes.first().copied()));
        }
        for home in homes {
            runs.entry(*home).or_default().push(Run {
                name: service.name.clone(),
                service: Some(service.id.clone()),
                state: said(one.health),
                address: one.found.address(service.url.as_deref()).and_then(short),
            });
        }
        if homes.is_empty() {
            homeless.push(one);
        }
    }
    let links = links(src, &machines);
    for (app, homes) in &links {
        for home in homes {
            runs.entry(*home).or_default().push(Run {
                name: app.name.clone(),
                service: None,
                state: said(app.health),
                address: app.found.address(Some(&app.url)).and_then(short),
            });
        }
    }
    for (name, machine) in &machines {
        let known = runs.entry(name).or_default();
        for told in &machine.runs {
            if !known.iter().any(|run| run.name.eq_ignore_ascii_case(told))
                && !told.contains(" CPU ")
            {
                known.push(Run {
                    name: told.clone(),
                    service: None,
                    state: Some(Health::Unknown),
                    address: None,
                });
            }
        }
        known.sort_by_key(|run| (by_need(run.state), run.name.to_lowercase()));
    }
    let mut seen_addresses = BTreeSet::new();
    let devices = map
        .links
        .iter()
        .filter(|link| link.label.as_deref() == Some("DHCP"))
        .filter(|link| !addresses.owner.contains_key(link.to.as_str()))
        .filter(|link| seen_addresses.insert(link.to.as_str()))
        .count();
    let routers: Vec<&str> = machines
        .iter()
        .filter(|(name, machine)| {
            let gate = gate.as_ref().and_then(|(_, home)| *home);
            what_of(machine.role.as_deref()) == What::Router || gate == Some(**name)
        })
        .map(|(name, _)| *name)
        .collect();
    let mut all = Builder {
        machines,
        cables,
        addresses,
        runs,
        measured: src.measured,
        others: others_of,
        out: Map::default(),
        seen: BTreeSet::new(),
    };
    let plain = |id: &str, name: String, what: What, to: Option<&str>| Spot {
        id: id.to_string(),
        name,
        what,
        to: to.map(str::to_string),
        by: None,
        label: None,
        address: None,
        count: None,
        state: None,
        runs: Vec::new(),
        target: None,
    };
    let count = all.machines.len();
    if count == 0 && gate.is_none() {
        return Map::default();
    }
    // What the rest hangs from: the router, or the network itself.
    let mut root = None;
    if !routers.is_empty() || gate.is_some() {
        let outside = plain(OUTSIDE, internet, What::Outside, None);
        all.out.spots.push(outside);
        all.out.router = true;
    }
    for router in &routers {
        all.reach(router, Some(OUTSIDE));
        root = root.or(Some(router.to_string()));
    }
    for spot in &mut all.out.spots {
        if routers.contains(&spot.id.as_str()) {
            spot.what = What::Router;
            // Its way out is a cable by what it is.
            spot.by = spot.by.or(Some(Join::Cable));
        }
    }
    if let (true, Some((one, _))) = (routers.is_empty(), &gate) {
        let id = format!("net:{}", one.service.id);
        let mut spot = plain(&id, one.service.name.clone(), What::Router, Some(OUTSIDE));
        spot.by = Some(Join::Cable);
        spot.state = said(one.health);
        spot.target = Some(Target::NetworkFirewall {
            source: one.service.id.clone(),
        });
        all.out.spots.push(spot);
        root = Some(id);
        homeless.retain(|other| !std::ptr::eq(*other, *one));
    }
    let root = root.unwrap_or_else(|| {
        let hub = plain(NETWORK, network, What::Network, None);
        all.out.spots.push(hub);
        NETWORK.to_string()
    });
    // The upper end of what is joined to no router, then what is joined to
    // nothing.
    // One that only its address names stands after those that have a name.
    let mut names: Vec<&str> = all.machines.keys().copied().collect();
    names.sort_by_key(|name| only_an_address(name));
    let joined = |name: &&str| all.cables.contains_key(*name);
    let (tops, rest): (Vec<&str>, Vec<&str>) = names
        .iter()
        .copied()
        .partition(|name| joined(name) && !below.contains(name));
    for name in tops.into_iter().chain(rest) {
        if !all.seen.contains(name) {
            all.out.loose += usize::from(!all.cables.contains_key(name));
            all.reach(name, Some(&root));
        }
    }
    if devices > 0 {
        let mut spot = plain(DEVICES, others, What::Devices, Some(&root));
        spot.count = u32::try_from(devices).ok();
        spot.target = Some(Target::Module {
            module: Module::Network,
        });
        all.out.spots.push(spot);
    }
    // What only joins the others is no machine to count.
    let own = |one: &&&Device| {
        let what = what_of(one.role.as_deref());
        matches!(what, What::Machine | What::Storage)
    };
    let counted: Vec<Health> = all
        .machines
        .values()
        .filter(own)
        .map(|one| all.health(one))
        .collect();
    all.out.machines = counted.len();
    all.out.answering = counted.iter().filter(|one| **one == Health::Up).count();
    let homeless = homeless.into_iter();
    all.out.homeless = homeless
        .map(|one| (one.health, one.service.name.clone()))
        .collect();
    all.out.links = links.iter().map(|(app, _)| app.health).collect();
    all.out
}

/// What is missing on the map, each with the way to it.
fn lacks(tx: &Texts<'_>, src: &Sources<'_>, map: &Map) -> Vec<Card> {
    let settings = src.settings.then_some(Target::Settings {
        part: SettingsPart::Services,
        item: None,
    });
    let card = |key: &str, count: usize, icon: &str, target: Option<Target>| Card {
        title: tx.count(&format!("map.lack.{key}"), count as u64),
        lines: vec![tx.t(&format!("map.lack.{key}.how"))],
        icon: Some(icon.to_string()),
        target,
        ..Card::default()
    };
    let mut out = Vec::new();
    if map.machines == 0 {
        let enrol = src.enrols.then_some(Target::EnrolmentForm);
        out.push(card("machines", 1, "pool", enrol.or(settings.clone())));
    }
    if !map.router {
        out.push(card("router", 1, "network", settings.clone()));
    }
    if !map.homeless.is_empty() {
        let count = map.homeless.len();
        out.push(card("services", count, "services", settings));
    }
    if map.loose > 0 {
        out.push(card("cables", map.loose, "networking", None));
    }
    out
}

fn what_word(tx: &Texts<'_>, what: What) -> String {
    tx.t(match what {
        What::Outside => "map.what.outside",
        What::Router => "map.what.router",
        What::Switch => "map.what.switch",
        What::Wireless => "map.what.wireless",
        What::Network => "map.what.network",
        What::Storage => "map.what.storage",
        What::Devices => "map.what.devices",
        _ => "map.what.machine",
    })
}

/// The rows of the list, in the order of the things on the map: a part of the
/// drawing without a screen of its own opens its row.
fn rows(tx: &Texts<'_>, map: &Map) -> Block {
    let name_of = |id: &String| {
        let to = map.spots.iter().find(|spot| spot.id == *id);
        to.map_or_else(String::new, |spot| spot.name.clone())
    };
    let row = |spot: &Spot| {
        let name = match (&spot.target, spot.count) {
            (Some(target), None) => Cell::Open {
                text: spot.name.clone(),
                target: target.clone(),
            },
            (_, Some(count)) => Cell::text(format!("{} ({count})", spot.name)),
            _ => Cell::text(&spot.name),
        };
        let by = match spot.by {
            Some(Join::Wireless) => tx.t("map.by.wireless"),
            Some(_) => tx.t("map.by.cable"),
            None => tx.t("map.by.untold"),
        };
        let to = spot.to.as_ref().map(|to| {
            let parts = [Some(name_of(to)), Some(by), spot.label.clone()];
            let parts: Vec<String> = parts.into_iter().flatten().collect();
            parts.join(" \u{b7} ")
        });
        let machine = !spot.id.starts_with("net:");
        vec![
            name,
            Cell::text(what_word(tx, spot.what)),
            Cell::optional(to.as_deref()),
            spot.address.as_ref().map_or(Cell::Empty, Cell::code),
            if spot.runs.is_empty() {
                Cell::Empty
            } else {
                Cell::Tags {
                    tags: spot.runs.iter().map(Run::told).collect(),
                }
            },
            if machine || spot.state.is_some() {
                tx.status_cell(spot.state.unwrap_or(Health::Up))
            } else {
                Cell::Empty
            },
        ]
    };
    Block::Table {
        title: tx.t("map.list"),
        note: None,
        columns: [
            "infra.name",
            "map.what",
            "map.joined",
            "network.address",
            "topology.runs",
            "infra.state",
        ]
        .map(|key| Column::text(tx.t(key)))
        .into(),
        rows: map.spots.iter().take(SPOTS_MAX).map(row).collect(),
    }
}

/// What does not answer, by name: at most two, then how many more. A service
/// without a machine is on no drawing, and it counts as the others do.
fn headline(tx: &Texts<'_>, map: &Map) -> (String, Health) {
    let mut wrong: Vec<(Health, &str)> = Vec::new();
    for spot in &map.spots {
        let own = spot.state.map(|state| (state, spot.name.as_str()));
        let runs = spot.runs.iter();
        let runs = runs.filter_map(|run| Some((run.state?, run.name.as_str())));
        wrong.extend(own.into_iter().chain(runs));
    }
    let homeless = map.homeless.iter();
    wrong.extend(homeless.map(|(state, name)| (*state, name.as_str())));
    // A program on two machines is still one.
    let mut told: Vec<(Health, &str)> = Vec::new();
    for one in wrong {
        if !told.contains(&one) {
            told.push(one);
        }
    }
    let wrong = told;
    for (state, key) in [
        (Health::Down, "map.silent"),
        (Health::Degraded, "map.needs"),
    ] {
        let named: Vec<&str> = wrong
            .iter()
            .filter(|(one, _)| *one == state)
            .map(|(_, name)| *name)
            .collect();
        let text = match named.as_slice() {
            [] => continue,
            [one] => tx.count(key, 1).replace("{names}", one),
            [one, other] => {
                let names = format!("{one} {} {other}", tx.t("map.and"));
                tx.count(key, 2).replace("{names}", &names)
            }
            [one, rest @ ..] => {
                let more = tx.count("map.more", rest.len() as u64);
                let names = format!("{one} {} {more}", tx.t("map.and"));
                tx.count(key, named.len() as u64).replace("{names}", &names)
            }
        };
        return (text, state);
    }
    if map.answering == map.machines {
        return (tx.t("map.fine"), Health::Up);
    }
    let unread = map.machines - map.answering;
    (tx.count("map.unread", unread as u64), Health::Unknown)
}

/// The screen of the map: the drawing, its answer, the same as a list, and
/// what is missing. With nothing to draw, only what to connect.
#[must_use]
pub fn screen(tx: &Texts<'_>, src: &Sources<'_>) -> Screen {
    let names = ["map.internet", "map.network", "map.devices"].map(|key| tx.t(key));
    let map = build(src, names);
    let lacks = lacks(tx, src, &map);
    let mut blocks = Vec::new();
    if map.spots.is_empty() {
        blocks.push(Block::Notice {
            title: tx.t("map.empty"),
            tone: Tone::NotConfigured,
            text: tx.t("map.empty.how"),
            detail: None,
            code: None,
        });
    } else {
        let (headline, health) = headline(tx, &map);
        let of = |part: usize, whole: usize| {
            let text = tx.t("map.of");
            text.replace("{part}", &part.to_string())
                .replace("{whole}", &whole.to_string())
        };
        // One that nothing asks, as a certificate in a file, neither answers
        // nor is silent.
        let programs = src
            .services
            .iter()
            .filter(|one| !is_folder(&one.service.capabilities))
            .map(|one| one.health);
        let programs = programs.chain(map.links.iter().copied());
        let programs = programs.filter(|health| *health != Health::Unknown);
        let (up, all) = programs.fold((0, 0), |(up, all), health| {
            (up + usize::from(health == Health::Up), all + 1)
        });
        let mut facts = vec![Fact {
            value: of(map.answering, map.machines),
            label: tx.t("map.machines"),
        }];
        if all > 0 {
            facts.push(Fact {
                value: of(up, all),
                label: tx.t("map.services"),
            });
        }
        let missing: Vec<&str> = lacks.iter().map(|lack| lack.title.as_str()).collect();
        blocks.push(Block::Hero {
            eyebrow: missing
                .first()
                .map_or_else(String::new, |one| one.to_string()),
            headline: headline.clone(),
            health,
            facts: facts.clone(),
        });
        let summary = format!(
            "{} {}: {}. {headline}",
            facts[0].value,
            facts[0].label,
            tx.t("map.title")
        );
        let list = rows(tx, &map);
        let spots = map.spots;
        blocks.push(Figure::Map { spots }.block(&summary));
        blocks.push(list);
    }
    let cables = map.loose > 0 || map.machines == 0;
    if !lacks.is_empty() {
        blocks.push(Block::Cards {
            title: tx.t("map.lacks"),
            style: CardStyle::Panel,
            cards: lacks,
        });
    }
    if cables {
        blocks.push(Block::Notice {
            title: tx.t("map.cable"),
            tone: Tone::NotConfigured,
            text: tx.t("map.cable.how"),
            detail: None,
            code: Some(CABLE.to_string()),
        });
    }
    for source in &src.topology.sources {
        if let Some(error) = source.section.failure() {
            blocks.push(tx.failed(format!("{} \u{b7} {}", source.source, source.part), error));
        }
    }
    Screen {
        module: Module::Infra,
        title: tx.t("map.title"),
        blocks,
    }
}

#[cfg(test)]
mod tests;
