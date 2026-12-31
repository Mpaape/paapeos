mod measured;

use super::*;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::service::ServiceInfo;
use paapeos_core::topology::Topology;
use std::net::IpAddr;

fn device(name: &str, kind: &str, health: Health) -> Device {
    Device {
        kind: kind.into(),
        caption: name.into(),
        sources: BTreeSet::new(),
        layers: BTreeSet::new(),
        name: name.into(),
        address: None,
        role: None,
        runs: Vec::new(),
        health,
    }
}

fn machine(name: &str, role: Option<&str>, health: Health) -> Device {
    Device {
        role: role.map(Into::into),
        ..device(name, "machine", health)
    }
}

fn link(layer: Layer, from: &str, to: &str, source: Option<&str>, label: Option<&str>) -> Link {
    Link {
        layer,
        source: source.map(Into::into),
        from: from.into(),
        to: to.into(),
        from_port: None,
        to_port: None,
        label: label.map(Into::into),
    }
}

fn cable(from: &str, to: &str, label: Option<&str>) -> Link {
    link(Layer::Physical, from, to, None, label)
}

fn holds(machine: &str, ip: &str) -> Link {
    let to = format!("address:{ip}");
    link(Layer::Logical, machine, &to, Some("pool"), Some("eth0"))
}

fn service(id: &str, runs_on: Option<&str>, health: Health) -> ServiceStatus {
    ServiceStatus {
        service: ServiceInfo {
            id: id.into(),
            name: id.into(),
            adapter: "web".into(),
            capabilities: Vec::new(),
            modules: Vec::new(),
            url: None,
            runs_on: runs_on.map(Into::into),
            place: None,
            health_url: None,
            url_is_page: true,
        },
        health,
        found: Default::default(),
        checked_at: None,
        on_purpose: false,
    }
}

fn topology(devices: Vec<Device>, links: Vec<Link>) -> Topology {
    Topology {
        devices,
        links,
        sources: Vec::new(),
    }
}

const NAMES: [&str; 6] = [
    "internet", "network", "devices", "meeting", "switch", "router",
];

fn drawn(map: &Topology, services: &[ServiceStatus]) -> Map {
    let measured = BTreeSet::from(["alfa".to_string(), "192.0.2.12:9100".to_string()]);
    let src = Sources {
        topology: map,
        services,
        links: &[],
        measured: &measured,
        detected: &Detected::default(),
        enrols: true,
        settings: true,
    };
    build(&src, NAMES.map(Into::into))
}

/// `id < what it hangs from`, in the order of the map.
fn tree(map: &Map) -> Vec<String> {
    let one = |spot: &Spot| match &spot.to {
        Some(to) => format!("{} < {to}", spot.id),
        None => spot.id.clone(),
    };
    map.spots.iter().map(one).collect()
}

#[test]
fn the_cables_make_the_tree_from_the_outside_in() {
    let map = topology(
        vec![
            machine("alfa", None, Health::Up),
            machine("edge", Some("Main router"), Health::Up),
            machine("hall", Some("Wi-Fi AP"), Health::Up),
            machine("rack", Some("switch"), Health::Up),
            machine("vault", Some("NAS"), Health::Down),
            machine("tablet", None, Health::Up),
        ],
        vec![
            cable("edge", "rack", Some("1 Gb")),
            cable("edge", "hall", None),
            // A neighbour tells the same cable from its other end.
            link(Layer::Physical, "alfa", "rack", Some("snmp"), Some("LLDP")),
            cable("hall", "tablet", None),
        ],
    );
    let map = drawn(&map, &[]);
    assert_eq!(
        tree(&map),
        [
            "net:outside",
            "edge < net:outside",
            "rack < edge",
            "hall < edge",
            "alfa < rack",
            "tablet < hall",
            "vault < edge",
        ]
    );
    let of = |id: &str| map.spots.iter().find(|spot| spot.id == id).unwrap();
    assert_eq!(of("edge").what, What::Router);
    assert_eq!(
        (of("rack").by, of("rack").label.as_deref()),
        (Some(Join::Cable), Some("1 Gb"))
    );
    // What a provider calls the relation is no label of a cable.
    assert_eq!(
        (of("alfa").by, of("alfa").label.as_deref()),
        (Some(Join::Cable), None)
    );
    assert_eq!(of("tablet").by, Some(Join::Wireless));
    // Nobody said how it is joined, and the map does not invent it.
    assert_eq!((of("vault").by, of("vault").what), (None, What::Storage));
    assert_eq!((map.loose, map.machines, map.answering), (1, 3, 2));
    assert!(map.router);
}

#[test]
fn without_a_router_the_machines_hang_from_the_network() {
    let devices = vec![
        machine("alfa", None, Health::Up),
        machine("beta", None, Health::Unknown),
    ];
    let map = drawn(&topology(devices, Vec::new()), &[]);
    assert_eq!(
        tree(&map),
        ["net:network", "alfa < net:network", "beta < net:network"]
    );
    assert!(!map.router && map.loose == 2);
    assert_eq!(map.spots[2].state, Some(Health::Unknown));
    // Only one that was measured has a screen of its own.
    assert!(map.spots[1].target.is_some() && map.spots[2].target.is_none());
}

#[test]
fn a_machine_only_its_address_names_stands_after_those_with_a_name() {
    let up = Health::Up;
    let map = topology(
        vec![
            machine("192.0.2.20", None, up),
            machine("192.0.2.30:9100", None, up),
            machine("2001:db8::7", None, up),
            machine("alfa", None, up),
            machine("beta", None, up),
        ],
        Vec::new(),
    );
    let names: Vec<String> = drawn(&map, &[])
        .spots
        .into_iter()
        .skip(1)
        .map(|spot| spot.name)
        .collect();
    assert_eq!(
        names,
        ["alfa", "beta", "192.0.2.20", "192.0.2.30", "2001:db8::7"]
    );
}

#[test]
fn a_service_stands_on_its_machine_or_on_the_one_that_holds_its_address() {
    let devices = vec![
        machine("alfa", None, Health::Up),
        machine("beta", None, Health::Up),
    ];
    let address: IpAddr = "192.0.2.12".parse().unwrap();
    let mut clues = paapeos_core::whereabouts::Clues::default();
    clues.held("beta", [address]);
    clues.resolves("mail.example.org", address);
    let mut mail = service("mail", None, Health::Up);
    mail.service.url = Some("https://mail.example.org".into());
    mail.found = clues.service(&mail.service, None);
    let services = [
        service("wiki", Some("alfa"), Health::Up),
        service("photos", Some("alfa"), Health::Down),
        mail,
        service("lost", Some("somewhere"), Health::Up),
    ];
    let links = vec![holds("beta", "192.0.2.12")];
    let map = drawn(&topology(devices, links), &services);
    let runs = |id: &str| {
        let spot = map.spots.iter().find(|spot| spot.id == id).unwrap();
        let names = spot.runs.iter().map(|run| run.name.as_str());
        names.collect::<Vec<_>>()
    };
    // What does not answer first.
    assert_eq!(runs("alfa"), ["photos", "wiki"]);
    assert_eq!(runs("beta"), ["mail"]);
    assert_eq!(map.homeless, [(Health::Up, "lost".to_string())]);
}

#[test]
fn a_machine_a_source_calls_by_its_address_is_the_one_that_holds_it() {
    let devices = vec![
        machine("beta", None, Health::Unknown),
        machine("192.0.2.12:9100", None, Health::Up),
    ];
    let map = drawn(&topology(devices, vec![holds("beta", "192.0.2.12")]), &[]);
    assert_eq!((map.machines, map.answering), (1, 1));
    let beta = &map.spots[1];
    assert_eq!((beta.name.as_str(), beta.state), ("beta", None));
    assert_eq!(beta.address.as_deref(), Some("192.0.2.12"));
    assert!(
        matches!(&beta.target, Some(Target::Machine { machine, .. }) if machine == "192.0.2.12:9100")
    );
}

#[test]
fn a_firewall_of_the_registry_is_the_router_and_its_leases_are_counted() {
    let lease = |ip: &str| {
        let (from, to) = (format!("lease:fw/{ip}/a"), format!("address:{ip}"));
        link(Layer::Logical, &from, &to, Some("fw"), Some("DHCP"))
    };
    let mut gate = service("fw", None, Health::Up);
    gate.service.capabilities = vec![Capability::Firewall];
    let links = vec![
        holds("alfa", "192.0.2.11"),
        lease("192.0.2.11"),
        lease("192.0.2.60"),
    ];
    let map = drawn(
        &topology(vec![machine("alfa", None, Health::Up)], links),
        &[gate],
    );
    assert_eq!(
        tree(&map),
        [
            "net:outside",
            "net:fw < net:outside",
            "alfa < net:fw",
            "net:devices < net:fw"
        ]
    );
    assert_eq!(map.spots[3].count, Some(1));
    assert!(map.homeless.is_empty());
}

fn screen_of(map: &Topology, services: &[ServiceStatus]) -> Screen {
    let i18n = I18n::load().unwrap();
    let tx = Texts {
        i18n: &i18n,
        lang: Lang::Pt,
        site: "Lab",
        adapters: &[],
        caller: None,
        asker: &paapeos_core::people::NOBODY,
    };
    let src = Sources {
        topology: map,
        services,
        links: &[],
        measured: &BTreeSet::new(),
        detected: &Detected::default(),
        enrols: true,
        settings: true,
    };
    screen(&tx, &src)
}

/// What was found wins over what was written, a program on two machines is on
/// both, and a link is on the map as a service is.
#[test]
fn a_program_stands_on_the_machines_it_was_found_on() {
    // The topology keeps what was written of the wiki.
    let mut alfa = machine("alfa", None, Health::Up);
    alfa.runs = vec!["Wiki".into(), "Backups".into()];
    let map = topology(vec![alfa, machine("beta", None, Health::Up)], Vec::new());
    let mut wiki = service("wiki", Some("alfa"), Health::Down);
    wiki.service.url = Some("http://wiki.media.svc:3000".into());
    wiki.found.machines = vec!["beta".into()];
    wiki.found.opens = Some("https://wiki.example.org".into());
    let mut shop = service("shop", None, Health::Up);
    shop.found.machines = vec!["alfa".into(), "beta".into()];
    let link = |name: &str, url: &str, on: &[&str]| App {
        name: name.into(),
        url: url.into(),
        category: "apps".into(),
        source: paapeos_core::model::AppSource::Declared,
        health: Health::Up,
        place: None,
        sign_in: None,
        found: paapeos_core::whereabouts::Found {
            machines: on.iter().map(|one| one.to_string()).collect(),
            ..Default::default()
        },
        checked_at: None,
    };
    let services = [wiki, shop];
    let links = [
        link("Photos", "https://photos.example.org", &["alfa"]),
        // The same address as the wiki, and one that nobody knows the machine of.
        link("Encyclopedia", "https://wiki.example.org/", &["beta"]),
        link("Elsewhere", "https://example.com", &[]),
    ];
    let src = Sources {
        topology: &map,
        services: &services,
        links: &links,
        measured: &BTreeSet::new(),
        detected: &Detected::default(),
        enrols: true,
        settings: true,
    };
    let map = build(&src, NAMES.map(Into::into));
    let runs = |id: &str| -> Vec<String> {
        let spot = map.spots.iter().find(|spot| spot.id == id).unwrap();
        spot.runs.iter().map(Run::told).collect()
    };
    assert_eq!(
        runs("alfa"),
        ["Backups", "Photos \u{b7} photos.example.org", "shop"]
    );
    assert_eq!(runs("beta"), ["wiki \u{b7} wiki.example.org", "shop"]);
    assert!(map.homeless.is_empty());
}

#[test]
fn an_empty_map_says_what_to_connect() {
    let screen = screen_of(&topology(Vec::new(), Vec::new()), &[]);
    let [Block::Notice { tone, .. }, Block::Cards { cards, .. }, Block::Notice { code, .. }] =
        screen.blocks.as_slice()
    else {
        panic!("{:?}", screen.blocks)
    };
    assert_eq!(*tone, Tone::NotConfigured);
    let ways: Vec<bool> = cards.iter().map(|card| card.target.is_some()).collect();
    assert_eq!(ways, [true, true], "enrol a machine, add the router");
    assert!(code
        .as_ref()
        .is_some_and(|code| code.contains("[[topology.links]]")));
}

#[test]
fn the_map_answers_with_what_does_not_and_lists_what_it_draws() {
    let map = topology(vec![machine("alfa", None, Health::Up)], Vec::new());
    let services = [
        service("dns", Some("alfa"), Health::Down),
        service("photos", Some("alfa"), Health::Down),
    ];
    let screen = screen_of(&map, &services);
    let [Block::Hero {
        headline,
        health,
        facts,
        ..
    }, Block::Figure { figure, .. }, Block::Table { rows, columns, .. }, ..] =
        screen.blocks.as_slice()
    else {
        panic!("{:?}", screen.blocks)
    };
    assert_eq!(headline, "dns e photos não respondem");
    assert_eq!(*health, Health::Down);
    assert_eq!([&facts[0].value, &facts[1].value], ["1 de 1", "0 de 2"]);
    let Figure::Map { spots } = figure else {
        panic!("{figure:?}")
    };
    assert_eq!(spots.len(), rows.len());
    assert!(rows.iter().all(|row| row.len() == columns.len()));
}

#[test]
fn a_service_without_a_machine_is_in_the_answer_too() {
    let map = topology(vec![machine("alfa", None, Health::Up)], Vec::new());
    let services = [
        service("dns", Some("alfa"), Health::Up),
        service("photos", None, Health::Down),
        // Nothing asks it: it neither answers nor is silent.
        service("authority", None, Health::Unknown),
    ];
    let screen = screen_of(&map, &services);
    let Some(Block::Hero {
        headline, facts, ..
    }) = screen.blocks.first()
    else {
        panic!("{:?}", screen.blocks)
    };
    assert_eq!(headline, "photos não responde");
    assert_eq!(facts[1].value, "1 de 2");
}
