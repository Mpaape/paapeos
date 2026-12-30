//! The map of what the network measured of itself (ADR 94).

use super::*;
use crate::detect::{Place, SeenDevice, SeenMove, SeenNetwork, SeenPoint, Why};
use paapeos_core::detect::report::{Kind, Medium};
use std::net::Ipv4Addr;

fn seen(name: Option<&str>, last: u8, place: Place) -> SeenDevice {
    let address = Ipv4Addr::new(192, 0, 2, last);
    SeenDevice {
        name: name.map(Into::into),
        machine: false,
        address,
        addresses: vec![address],
        kind: Kind::Unknown,
        sure: false,
        medium: None,
        told: false,
        speed: None,
        place,
        since: None,
        present: true,
        answered: 1_767_225_600,
        gateway: false,
    }
}

fn at(point: usize, with: &[&str], apart: &[&str]) -> Place {
    let list = |all: &[&str]| all.iter().map(|one| (*one).to_string()).collect();
    Place::At {
        point,
        with: list(with),
        apart: list(apart),
    }
}

/// A router and a printer at one point, two machines at another.
fn network() -> Detected {
    let machine = |name, last| SeenDevice {
        machine: true,
        kind: Kind::Computer,
        sure: true,
        medium: Some(Medium::Cable),
        told: true,
        speed: Some(1000),
        ..seen(Some(name), last, at(1, &["beta"], &["Upstairs"]))
    };
    Detected {
        on: true,
        networks: vec![SeenNetwork {
            prefix: "192.0.2.0/24".into(),
            points: vec![
                SeenPoint::default(),
                SeenPoint {
                    up: Some(0),
                    switch: true,
                },
            ],
            devices: vec![
                SeenDevice {
                    gateway: true,
                    kind: Kind::Router,
                    sure: true,
                    ..seen(None, 1, at(0, &["Upstairs"], &["alfa", "beta"]))
                },
                machine("alfa", 11),
                machine("beta", 12),
                SeenDevice {
                    kind: Kind::Printer,
                    sure: true,
                    medium: Some(Medium::Cable),
                    ..seen(
                        Some("Upstairs"),
                        60,
                        at(0, &["192.0.2.1"], &["alfa", "beta"]),
                    )
                },
                SeenDevice {
                    medium: Some(Medium::Air),
                    ..seen(None, 70, Place::Unknown(Why::Air))
                },
            ],
            moves: Vec::new(),
            watchers: 3,
            measured: Some(1_767_225_600),
        }],
    }
}

fn machines() -> Topology {
    let devices = vec![
        machine("alfa", None, Health::Up),
        machine("beta", None, Health::Up),
    ];
    topology(
        devices,
        vec![holds("alfa", "192.0.2.11"), holds("beta", "192.0.2.12")],
    )
}

fn drawn_with(map: &Topology, detected: &Detected) -> Map {
    let src = Sources {
        topology: map,
        services: &[],
        links: &[],
        measured: &BTreeSet::new(),
        detected,
        enrols: true,
        settings: true,
    };
    build(&src, NAMES.map(Into::into))
}

fn spot<'a>(map: &'a Map, id: &str) -> &'a Spot {
    let mut all = map.spots.iter();
    all.find(|spot| spot.id == id)
        .unwrap_or_else(|| panic!("no {id} in {:?}", tree(map)))
}

#[test]
fn with_nothing_declared_the_measurement_makes_the_tree() {
    let map = drawn_with(&machines(), &network());
    assert_eq!(
        tree(&map),
        [
            "net:outside",
            "net:gateway < net:outside",
            "net:point-0-0 < net:gateway",
            "net:point-0-1 < net:point-0-0",
            "alfa < net:point-0-1",
            "beta < net:point-0-1",
            "seen:192.0.2.60 < net:point-0-0",
            "net:devices < net:gateway",
        ]
    );
    // The router has no name of its own, and hangs from no switch.
    assert_eq!(spot(&map, "net:gateway").name, "router");
    let (near, far) = (spot(&map, "net:point-0-0"), spot(&map, "net:point-0-1"));
    assert_eq!((near.name.as_str(), near.what), ("meeting", What::Point));
    assert_eq!((far.name.as_str(), far.what), ("switch", What::Switch));
    let alfa = spot(&map, "alfa");
    assert_eq!(alfa.by, Some(Join::Measured));
    assert_eq!(alfa.label.as_deref(), Some("1 Gb/s"));
    let printer = spot(&map, "seen:192.0.2.60");
    assert_eq!(
        (printer.what, printer.by),
        (What::Printer, Some(Join::Measured))
    );
    // The one without a cable is only counted.
    assert_eq!(spot(&map, "net:devices").count, Some(1));
    assert_eq!((map.loose, map.router), (0, true));
}

#[test]
fn a_cable_that_was_declared_stays_while_the_measurement_agrees() {
    let mut map = machines();
    map.devices
        .push(machine("rack", Some("switch"), Health::Up));
    map.links.push(cable("rack", "alfa", Some("2.5 Gb")));
    map.links.push(cable("rack", "beta", None));
    let drawn = drawn_with(&map, &network());
    let alfa = spot(&drawn, "alfa");
    assert_eq!(
        (alfa.to.as_deref(), alfa.by),
        (Some("rack"), Some(Join::Cable))
    );
    assert_eq!(alfa.label.as_deref(), Some("2.5 Gb"));
    assert!(drawn.notes.confirmed.contains("alfa") && drawn.notes.contradicted.is_empty());
}

#[test]
fn a_declared_cable_the_measurement_contradicts_is_not_drawn_and_the_list_says_since_when() {
    let mut map = machines();
    map.devices.push(machine("gama", None, Health::Up));
    map.devices
        .push(machine("rack", Some("switch"), Health::Up));
    map.links.push(holds("gama", "192.0.2.13"));
    for machine in ["alfa", "beta", "gama"] {
        map.links.push(cable("rack", machine, None));
    }
    let mut detected = network();
    detected.networks[0].devices.push(SeenDevice {
        machine: true,
        since: Some(1_767_225_600),
        ..seen(Some("gama"), 13, at(0, &["Upstairs"], &["alfa", "beta"]))
    });
    let drawn = drawn_with(&map, &detected);
    let gama = spot(&drawn, "gama");
    assert_eq!(gama.to.as_deref(), Some("net:point-0-0"));
    assert_eq!(gama.by, Some(Join::Measured));
    assert_eq!(spot(&drawn, "alfa").to.as_deref(), Some("rack"));
    let i18n = I18n::load().unwrap();
    let tx = Texts {
        i18n: &i18n,
        lang: Lang::En,
        site: "Lab",
        adapters: &[],
        caller: None,
        asker: &paapeos_core::people::NOBODY,
    };
    let said = detected::declared(&tx, &drawn.notes, "gama").unwrap();
    assert!(said.contains("disagrees since 2026-01-01"), "{said}");
}

#[test]
fn what_is_not_sure_hangs_by_a_line_that_says_so_and_what_is_gone_only_in_the_list() {
    let mut detected = network();
    let devices = &mut detected.networks[0].devices;
    devices[1].place = Place::Near {
        point: 1,
        apart: vec!["Upstairs".into()],
        rounds: 3,
    };
    devices[3].present = false;
    let drawn = drawn_with(&machines(), &detected);
    let alfa = spot(&drawn, "alfa");
    assert_eq!((alfa.to.as_deref(), alfa.by), (Some("net:point-0-1"), None));
    assert_eq!((alfa.label.as_deref(), drawn.loose), (None, 1));
    assert!(!tree(&drawn).iter().any(|one| one.contains("192.0.2.60")));
}

/// The table `title` of `screen`, its rows as text, and its note.
fn table(screen: &Screen, wanted: &str) -> (Vec<String>, String) {
    let found = screen.blocks.iter().find_map(|block| match block {
        Block::Table {
            title, rows, note, ..
        } if title == wanted => Some((rows, note.clone().unwrap_or_default())),
        _ => None,
    });
    let (rows, note) = found.unwrap_or_else(|| panic!("no {wanted}"));
    let rows = rows.iter().map(|row| {
        let words = row.iter().map(|cell| match cell {
            Cell::Text { text } | Cell::Code { text } => text.as_str(),
            _ => "-",
        });
        words.collect::<Vec<_>>().join(" | ")
    });
    (rows.collect(), note)
}

#[test]
fn the_list_says_how_sure_each_place_is_and_always_what_is_not_seen() {
    let mut detected = network();
    detected.networks[0].devices[3].present = false;
    detected.networks[0].devices[1].place = at(1, &["beta"], &["192.0.2.1"]);
    detected.networks[0].moves = vec![
        SeenMove {
            device: "alfa".into(),
            at: time::now_unix() - 60,
            from: vec!["Upstairs".into()],
            to: vec!["beta".into()],
        },
        SeenMove {
            device: "beta".into(),
            at: 1_700_000_000,
            ..SeenMove::default()
        },
    ];
    let i18n = I18n::load().unwrap();
    for (lang, found, moved) in [
        (Lang::En, "Found on the network", "Moved"),
        (Lang::Pt, "Encontrados na rede", "Mudou de lugar"),
        (Lang::Es, "Encontrados en la red", "Cambi\u{f3} de lugar"),
    ] {
        let tx = Texts {
            i18n: &i18n,
            lang,
            site: "Lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let src = Sources {
            topology: &machines(),
            services: &[],
            links: &[],
            measured: &BTreeSet::new(),
            detected: &detected,
            enrols: false,
            settings: false,
        };
        let screen = screen(&tx, &src);
        let (rows, note) = table(&screen, found);
        assert_eq!(rows.len(), 5);
        // The one that is gone stands last, with no place.
        let gone = rows.last().unwrap();
        assert!(
            gone.contains("Upstairs") && gone.contains("2026-01-01"),
            "{gone}"
        );
        assert!(gone.ends_with(&tx.t("figure.part_silent")), "{gone}");
        assert!(note.contains(&tx.t("map.measured.same.limit")), "{note}");
        // A row ends with a word: the sentence before it is in its sheet.
        assert!(rows[1].ends_with(&tx.t("map.by.measured")), "{}", rows[1]);
        assert!(rows[3].ends_with(&tx.t("map.by.unknown")), "{}", rows[3]);
        // The router is called by what it is, here as on the drawing.
        let router = tx.t("map.what.router");
        assert!(rows[0].starts_with(&router), "{}", rows[0]);
        assert!(rows[1].contains(&router), "{}", rows[1]);
        // When it was measured is said once of a device, after all that was.
        let dated = tx.t("map.measured.when");
        let dated = dated.split('{').next().unwrap_or_default();
        assert!(rows[1].contains(dated), "{lang:?}: {}", rows[1]);
        for row in &rows {
            assert!(!row.contains(['{', '}']), "{lang:?}: {row}");
            assert!(row.matches(dated).count() <= 1, "{lang:?}: {row}");
        }
        // What moved long ago is told no more.
        let (moves, _) = table(&screen, moved);
        assert_eq!(moves.len(), 1);
        assert!(moves[0].starts_with("alfa"), "{moves:?}");
    }
}
