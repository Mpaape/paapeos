//! The network screen says the one main thing first, and offers buttons
//! and forms only to a caller who may act.

use super::*;
use paapeos_core::network::{FilterStatus, LocalRecord, NameRule};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::section::Failure;

fn with<R>(lang: Lang, run: impl FnOnce(&Texts) -> R) -> R {
    let i18n = I18n::load().unwrap();
    run(&Texts {
        i18n: &i18n,
        lang,
        site: "Home lab",
        adapters: &[],
        caller: None,
        asker: &paapeos_core::people::NOBODY,
    })
}

fn view(id: &str, protection: Protection) -> FilterView {
    FilterView {
        id: id.into(),
        name: id.to_uppercase(),
        status: Section::Ready(FilterStatus {
            protection,
            resumes_in_seconds: (protection == Protection::Paused).then_some(300),
            queries: 100,
            blocked: 25,
        }),
    }
}

fn headline_of(blocks: &[Block]) -> (String, Health) {
    match blocks.first() {
        Some(Block::Hero {
            headline, health, ..
        }) => (headline.clone(), *health),
        other => panic!("the screen opens with a hero, not {other:?}"),
    }
}

fn commands(blocks: &[Block]) -> Vec<Command> {
    let mut found = Vec::new();
    for block in blocks {
        match block {
            Block::Table { rows, .. } => {
                for cell in rows.iter().flatten() {
                    if let Cell::Command { command, .. } = cell {
                        found.push(command.clone());
                    }
                }
            }
            Block::Form { command, .. } => found.push(command.clone()),
            _ => {}
        }
    }
    found
}

#[test]
fn one_main_thing_first_the_worst_one() {
    with(Lang::En, |tx| {
        let all = filters(
            tx,
            &[view("a", Protection::On), view("b", Protection::On)],
            false,
        );
        assert_eq!(
            headline_of(&all),
            ("Everything is being filtered".to_string(), Health::Up)
        );
        let paused = filters(
            tx,
            &[view("a", Protection::On), view("b", Protection::Paused)],
            false,
        );
        assert_eq!(
            headline_of(&paused),
            ("Filtering is paused on B".to_string(), Health::Degraded)
        );
        let broken = FilterView {
            status: Section::Failed(Failure::from("pihole: HTTP 502".to_string())),
            ..view("c", Protection::On)
        };
        assert_eq!(headline_of(&filters(tx, &[broken], false)).1, Health::Down);
        assert!(
            filters(tx, &[], true).is_empty(),
            "nothing to say without a filter"
        );
    });
    with(Lang::Pt, |tx| {
        let all = filters(tx, &[view("a", Protection::On)], false);
        assert_eq!(headline_of(&all).0, "Tudo está sendo filtrado");
    });
}

#[test]
fn buttons_only_for_a_caller_who_may_act() {
    with(Lang::En, |tx| {
        let rows = [view("a", Protection::On), view("b", Protection::Paused)];
        assert!(commands(&filters(tx, &rows, false)).is_empty());
        let acting = commands(&filters(tx, &rows, true));
        assert_eq!(
            acting,
            vec![
                Command::Network {
                    act: NetworkAction::PauseFiltering {
                        source: "a".into(),
                        minutes: QUICK_PAUSE_MINUTES
                    }
                },
                Command::Network {
                    act: NetworkAction::ResumeFiltering { source: "b".into() }
                },
            ]
        );
    });
}

#[test]
fn the_detail_lists_and_offers_forms_to_operators() {
    let detail = FilterDetail {
        id: "dns".into(),
        name: "Home DNS".into(),
        status: view("dns", Protection::On).status,
        top_blocked: Section::Ready(Vec::new()),
        records: Section::Ready(vec![LocalRecord {
            name: "nas.example.org".into(),
            answer: "192.0.2.10".into(),
        }]),
        rules: Section::Ready(vec![NameRule {
            name: "ads.example.org".into(),
            list: ListKind::Block,
        }]),
        leases: Section::NotConfigured,
    };
    with(Lang::En, |tx| {
        let read = filter(tx, &detail, false);
        assert_eq!(read.title, "Home DNS");
        assert!(commands(&read.blocks).is_empty());
        let json = serde_json::to_string(&read).unwrap();
        assert!(json.contains("nas.example.org") && json.contains("always block"));
        assert!(
            !json.contains("DHCP leases"),
            "a filter without DHCP says nothing of it"
        );
        let acting = commands(&filter(tx, &detail, true).blocks);
        assert_eq!(acting.len(), 5, "pause, remove, take off, and two forms");
        assert!(acting.contains(&Command::NetworkForm {
            source: "dns".into(),
            form: NetworkForm::ListName
        }));
    });
}

fn mesh(online: usize, probe: Probe) -> paapeos_core::network::AccessView {
    paapeos_core::network::AccessView {
        id: "vpn".into(),
        name: "Mesh".into(),
        kind: paapeos_core::network::AccessKind::Mesh,
        peers: Section::Ready(
            (0..online + 1)
                .map(|n| paapeos_core::network::Peer {
                    id: n.to_string(),
                    name: format!("device-{n}"),
                    owner: None,
                    addresses: Vec::new(),
                    online: Some(n < online),
                    last_seen: None,
                    enabled: true,
                    key_expiry: None,
                    routes: None,
                })
                .collect(),
        ),
        probe: Section::Ready(probe),
        keys: Section::NotConfigured,
        read_only: false,
    }
}

use paapeos_core::network::Probe;

/// A rule may let somebody act on one filter alone: only its row has one.
#[test]
fn a_button_only_on_the_rows_of_the_filters_one_acts_on() {
    with(Lang::En, |tx| {
        let rows = [view("a", Protection::On), view("b", Protection::On)];
        let blocks = services_by(tx, &rows, &[], &|id| id == "b");
        assert_eq!(
            commands(&blocks),
            vec![Command::Network {
                act: NetworkAction::PauseFiltering {
                    source: "b".into(),
                    minutes: QUICK_PAUSE_MINUTES
                }
            }]
        );
        let Some(Block::Table { columns, rows, .. }) = blocks.last() else {
            panic!("a table");
        };
        assert!(rows.iter().all(|row| row.len() == columns.len()));
    });
}

#[test]
fn with_only_a_way_in_the_main_thing_is_how_many_devices_are_in() {
    let works = Probe {
        works: true,
        issues: Vec::new(),
    };
    with(Lang::En, |tx| {
        let blocks = services(tx, &[], &[mesh(2, works.clone())], true);
        assert_eq!(headline_of(&blocks).0, "2 devices connected");
        let with_filter = services(
            tx,
            &[view("dns", Protection::On)],
            &[mesh(1, works.clone())],
            true,
        );
        let Some(Block::Hero {
            headline, facts, ..
        }) = with_filter.first()
        else {
            panic!("a hero first");
        };
        assert_eq!(headline, "Everything is being filtered");
        assert_eq!(facts.last().unwrap().value, "1");
        let refused = Probe {
            works: false,
            issues: vec![paapeos_core::network::access::ProbeIssue::PrivateAddress {
                address: "192.168.77.2".into(),
            }],
        };
        let place = access::place(tx, &mesh(0, refused), true, false);
        let json = serde_json::to_string(&place).unwrap();
        assert!(json.contains("192.168.77.2 is a private address"), "{json}");
        assert!(
            json.contains("remote_access = true"),
            "the form is replaced by how to turn it on"
        );
        assert!(!json.contains("enrol_device"));
        let open = access::place(tx, &mesh(0, works), true, true);
        assert!(serde_json::to_string(&open)
            .unwrap()
            .contains("enrol_device"));
    });
}

#[test]
fn a_read_only_tailnet_shows_when_keys_end_and_what_is_offered_and_offers_no_button() {
    use paapeos_core::network::access::{AccessKey, KeyExpiry, KeyKind, PeerRoute};
    let works = Probe {
        works: true,
        issues: Vec::new(),
    };
    let mut tailnet = mesh(1, works.clone());
    tailnet.read_only = true;
    if let Section::Ready(peers) = &mut tailnet.peers {
        peers[0].key_expiry = Some(KeyExpiry::Never);
        peers[0].routes = Some(vec![
            PeerRoute {
                prefix: "0.0.0.0/0".into(),
                approved: true,
            },
            PeerRoute {
                prefix: "::/0".into(),
                approved: true,
            },
            PeerRoute {
                prefix: "192.0.2.0/24".into(),
                approved: false,
            },
        ]);
        peers[1].key_expiry = Some(KeyExpiry::At { at: 1_000 });
    }
    tailnet.keys = Section::Ready(vec![AccessKey {
        id: "kAuth1CNTRL".into(),
        kind: KeyKind::Auth,
        description: Some("router".into()),
        created: None,
        expires: Some(4_000_000_000),
    }]);
    with(Lang::En, |tx| {
        let place = access::place(tx, &tailnet, true, true);
        assert!(
            commands(&place.blocks).is_empty(),
            "neither revoke nor enrol"
        );
        let json = serde_json::to_string(&place).unwrap();
        assert!(
            json.contains("Key ends") && json.contains("never"),
            "{json}"
        );
        assert!(json.contains("ended 1970-01-01T00:16:40Z"), "{json}");
        assert!(
            json.contains("exit node, 192.0.2.0/24 (waiting for approval)"),
            "one exit node for both families: {json}"
        );
        assert!(json.contains("kAuth1CNTRL") && json.contains("joins devices"));
        assert!(json.contains("only reads this way in"));
        // A way in that tells none of it shows none of those columns.
        let plain = access::place(tx, &mesh(1, works.clone()), true, true);
        let json = serde_json::to_string(&plain).unwrap();
        assert!(!json.contains("Key ends") && !json.contains("Keys"));
    });
}

#[test]
fn a_firewall_alone_says_what_is_open_and_offers_nothing_to_press() {
    use paapeos_core::network::firewall::{Certificate, Opening};
    let view = paapeos_core::network::FirewallView {
        id: "edge".into(),
        name: "Edge".into(),
        exposure: Section::Ready(vec![Opening {
            id: "1".into(),
            zone: "WAN".into(),
            protocol: "tcp".into(),
            port: String::new(),
            from: "198.51.100.7".into(),
            to: "192.0.2.10".into(),
            forward: false,
            description: "admin".into(),
        }]),
        zones: Section::Ready(Vec::new()),
        rules: Section::Ready(Vec::new()),
        forwards: Section::NotConfigured,
        leases: Section::NotConfigured,
        certificates: Section::Ready(vec![Certificate {
            name: "old".into(),
            subject: "fw.example.org".into(),
            expires: 10,
            in_use: None,
        }]),
    };
    with(Lang::En, |tx| {
        let blocks = firewall::blocks(tx, std::slice::from_ref(&view), 100, true);
        assert_eq!(
            headline_of(&blocks),
            (
                "1 item is open to the outside".to_string(),
                Health::Degraded
            )
        );
        let place = firewall::place(tx, &view, 100);
        assert!(commands(&place.blocks).is_empty());
        let json = serde_json::to_string(&place).unwrap();
        assert!(json.contains("198.51.100.7 can reach 192.0.2.10 on every TCP port, through WAN."));
        assert!(json.contains("\"ended\""));
    });
}
