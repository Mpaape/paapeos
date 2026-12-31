//! Firewalls on the Network screen, read only: what is open to the
//! outside in plain words first, then zones, rules, port forwards, DHCP
//! leases and certificates on the firewall's own place.

use super::super::Texts;
use paapeos_core::model::{time, Health, Module};
use paapeos_core::network::firewall::{
    ending_soon, Direction, FirewallRule, Opening, PortForward, RuleAction,
};
use paapeos_core::network::FirewallView;
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Cell, Column, Fact, Screen, Target, Tone};
use paapeos_core::Section;

/// One opening, as a sentence.
fn sentence(tx: &Texts, opening: &Opening) -> String {
    let protocol = if opening.protocol.eq_ignore_ascii_case("any") || opening.protocol.is_empty() {
        tx.t("network.any_protocol")
    } else {
        opening.protocol.to_uppercase()
    };
    let what = if opening.port.is_empty() {
        tx.t("network.port_all").replace("{protocol}", &protocol)
    } else {
        tx.t("network.port_one")
            .replace("{protocol}", &protocol)
            .replace("{port}", &opening.port)
    };
    let key = if opening.from == "any" {
        "network.open_any"
    } else {
        "network.open_from"
    };
    tx.t(key)
        .replace("{from}", &opening.from)
        .replace("{to}", &opening.to)
        .replace("{what}", &what)
        .replace("{zone}", &opening.zone)
}

fn count<T>(tx: &Texts, section: &Section<Vec<T>>) -> Cell {
    match section {
        Section::Ready(items) => Cell::text(items.len().to_string()),
        Section::NotConfigured => Cell::Empty,
        Section::Failed(error) => Cell::Warning {
            text: tx.why(error),
        },
    }
}

/// The firewalls on the Network screen: a hero when nothing else is
/// configured, then a row each. Nothing when none is configured.
#[must_use]
pub fn blocks(tx: &Texts, views: &[FirewallView], now: u64, alone: bool) -> Vec<Block> {
    if views.is_empty() {
        return Vec::new();
    }
    let mut blocks = Vec::new();
    let open: usize = views
        .iter()
        .filter_map(|view| view.exposure.ready())
        .map(Vec::len)
        .sum();
    let ending: usize = views
        .iter()
        .filter_map(|view| view.certificates.ready())
        .map(|list| ending_soon(list, now).len())
        .sum();
    if alone {
        let headline = if open == 0 {
            tx.t("network.nothing_open")
        } else {
            tx.count("network.openings", open as u64)
        };
        blocks.push(Block::Hero {
            eyebrow: tx.t("network.firewalls"),
            headline,
            health: if ending > 0 {
                Health::Degraded
            } else {
                Health::Up
            },
            facts: vec![Fact {
                value: ending.to_string(),
                label: tx.t("network.certificates_ending"),
            }],
        });
    }
    blocks.push(Block::Table {
        title: tx.t("network.firewalls"),
        note: Some(tx.t("network.firewalls_note")),
        columns: vec![
            Column::text(tx.t("infra.name")),
            Column::number(tx.t("network.open_outside")),
            Column::number(tx.t("network.forwards")),
            Column::text(tx.t("network.certificates_ending")),
        ],
        rows: views
            .iter()
            .map(|view| {
                let certificates = match &view.certificates {
                    Section::Ready(list) => match ending_soon(list, now).len() {
                        0 => Cell::Status {
                            health: Health::Up,
                            label: tx.t("network.none_ending"),
                        },
                        soon => Cell::Status {
                            health: Health::Degraded,
                            label: soon.to_string(),
                        },
                    },
                    Section::NotConfigured => Cell::Empty,
                    Section::Failed(error) => Cell::Warning {
                        text: tx.why(error),
                    },
                };
                vec![
                    Cell::Open {
                        text: view.name.clone(),
                        target: Target::NetworkFirewall {
                            source: view.id.clone(),
                        },
                    },
                    count(tx, &view.exposure),
                    count(tx, &view.forwards),
                    certificates,
                ]
            })
            .collect(),
    });
    blocks
}

fn action(tx: &Texts, action: RuleAction) -> Cell {
    let (health, key) = match action {
        RuleAction::Pass => (Health::Up, "network.pass"),
        RuleAction::Block => (Health::Down, "network.block_action"),
        RuleAction::Reject => (Health::Down, "network.reject"),
        _ => (Health::Unknown, "network.unknown"),
    };
    Cell::Status {
        health,
        label: tx.t(key),
    }
}

fn direction(tx: &Texts, direction: Direction) -> String {
    tx.t(match direction {
        Direction::In => "network.in",
        Direction::Out => "network.out",
        Direction::Any => "network.both",
        _ => "network.unknown",
    })
}

fn rule_row(tx: &Texts, rule: &FirewallRule) -> Vec<Cell> {
    vec![
        Cell::text(if rule.description.is_empty() {
            rule.id.clone()
        } else {
            rule.description.clone()
        }),
        if rule.enabled {
            action(tx, rule.action)
        } else {
            Cell::Status {
                health: Health::Unknown,
                label: tx.t("network.rule_off"),
            }
        },
        Cell::Tags {
            tags: if rule.zones.is_empty() {
                vec![tx.t("network.every_zone")]
            } else {
                rule.zones.clone()
            },
        },
        Cell::text(direction(tx, rule.direction)),
        Cell::code(rule.protocol.as_str()),
        Cell::code(rule.source.as_str()),
        Cell::code(rule.destination.as_str()),
        Cell::code(rule.port.as_str()),
    ]
}

fn forward_row(forward: &PortForward) -> Vec<Cell> {
    vec![
        Cell::text(forward.description.as_str()),
        Cell::code(forward.zone.as_str()),
        Cell::code(format!("{} {}", forward.protocol, forward.port)),
        Cell::code(forward.source.as_str()),
        Cell::code(if forward.target_port.is_empty() {
            forward.target.clone()
        } else {
            format!("{}:{}", forward.target, forward.target_port)
        }),
    ]
}

/// The place of one firewall.
#[must_use]
pub fn place(tx: &Texts, view: &FirewallView, now: u64) -> Screen {
    let open = view.exposure.ready().map_or(0, Vec::len);
    let mut blocks = vec![Block::Hero {
        eyebrow: view.name.clone(),
        headline: if open == 0 {
            tx.t("network.nothing_open")
        } else {
            tx.count("network.openings", open as u64)
        },
        health: Health::Up,
        facts: Vec::new(),
    }];
    blocks.push(match &view.exposure {
        Section::Ready(openings) if openings.is_empty() => Block::Notice {
            title: tx.t("network.open_outside"),
            tone: Tone::Good,
            text: tx.t("network.nothing_open_detail"),
            detail: None,
            code: None,
        },
        Section::Ready(openings) => Block::Table {
            title: tx.t("network.open_outside"),
            note: Some(tx.t("network.open_note")),
            columns: vec![
                Column::text(tx.t("network.what_is_open")),
                Column::text(tx.t("network.through")),
                Column::text(tx.t("network.description")),
            ],
            rows: openings
                .iter()
                .map(|opening| {
                    vec![
                        Cell::text(sentence(tx, opening)),
                        Cell::text(tx.t(if opening.forward {
                            "network.a_forward"
                        } else {
                            "network.a_rule"
                        })),
                        Cell::text(opening.description.as_str()),
                    ]
                })
                .collect(),
        },
        Section::NotConfigured => tx.empty(tx.t("network.open_outside")),
        Section::Failed(error) => tx.failed(tx.t("network.open_outside"), error),
    });
    blocks.push(Block::Notice {
        title: String::new(),
        tone: Tone::Empty,
        text: tx.t("network.read_only"),
        detail: Some(tx.t("network.read_only_why")),
        code: None,
    });
    let table = |title: &str, columns: Vec<Column>, rows: Vec<Vec<Cell>>| {
        if rows.is_empty() {
            tx.empty(tx.t(title))
        } else {
            Block::Table {
                title: tx.t(title),
                note: None,
                columns,
                rows,
            }
        }
    };
    let mut push = |title: &str, data: Section<Block>| match data {
        Section::Ready(block) => blocks.push(block),
        Section::NotConfigured => {}
        Section::Failed(error) => blocks.push(tx.failed(tx.t(title), &error)),
    };
    push(
        "network.certificates",
        super::map(&view.certificates, |list| {
            let soon = ending_soon(list, now);
            table(
                "network.certificates",
                vec![
                    Column::text(tx.t("infra.name")),
                    Column::text(tx.t("network.subject")),
                    Column::text(tx.t("network.expires")),
                    Column::text(tx.t("infra.state")),
                ],
                list.iter()
                    .map(|certificate| {
                        let ends = soon.contains(&certificate);
                        vec![
                            Cell::text(certificate.name.as_str()),
                            Cell::code(certificate.subject.as_str()),
                            Cell::text(format::timestamp(&time::rfc3339(certificate.expires))),
                            if certificate.expires <= now {
                                Cell::Status {
                                    health: Health::Down,
                                    label: tx.t("network.ended"),
                                }
                            } else if ends {
                                Cell::Status {
                                    health: Health::Degraded,
                                    label: tx.t("network.ends_soon"),
                                }
                            } else {
                                Cell::Status {
                                    health: Health::Up,
                                    label: tx.t("network.valid"),
                                }
                            },
                        ]
                    })
                    .collect(),
            )
        }),
    );
    push(
        "network.zones",
        super::map(&view.zones, |zones| {
            table(
                "network.zones",
                vec![
                    Column::text(tx.t("infra.name")),
                    Column::text(tx.t("network.faces_internet")),
                ],
                zones
                    .iter()
                    .map(|zone| {
                        vec![
                            Cell::text(format!("{} ({})", zone.name, zone.id)),
                            Cell::text(tx.t(if zone.outside {
                                "network.yes"
                            } else {
                                "network.no"
                            })),
                        ]
                    })
                    .collect(),
            )
        }),
    );
    push(
        "network.rules",
        super::map(&view.rules, |rules| {
            table(
                "network.firewall_rules",
                vec![
                    Column::text(tx.t("network.description")),
                    Column::text(tx.t("network.action")),
                    Column::text(tx.t("network.zones")),
                    Column::text(tx.t("network.direction")),
                    Column::text(tx.t("network.protocol")),
                    Column::text(tx.t("network.from")),
                    Column::text(tx.t("network.to")),
                    Column::text(tx.t("network.port")),
                ],
                rules.iter().map(|rule| rule_row(tx, rule)).collect(),
            )
        }),
    );
    push(
        "network.forwards",
        super::map(&view.forwards, |forwards| {
            table(
                "network.forwards",
                vec![
                    Column::text(tx.t("network.description")),
                    Column::text(tx.t("network.zones")),
                    Column::text(tx.t("network.port")),
                    Column::text(tx.t("network.from")),
                    Column::text(tx.t("network.to")),
                ],
                forwards.iter().map(forward_row).collect(),
            )
        }),
    );
    push(
        "network.leases",
        super::map(&view.leases, |leases| {
            table(
                "network.leases",
                vec![
                    Column::text(tx.t("network.address")),
                    Column::text(tx.t("network.device")),
                    Column::text(tx.t("network.expires")),
                ],
                leases
                    .iter()
                    .map(|lease| {
                        vec![
                            Cell::code(lease.address.as_str()),
                            lease.host.as_deref().map_or(Cell::Empty, Cell::text),
                            lease.expires.map_or_else(
                                || Cell::text(tx.t("network.fixed")),
                                |at| Cell::text(format::timestamp(&time::rfc3339(at))),
                            ),
                        ]
                    })
                    .collect(),
            )
        }),
    );
    let again = Target::NetworkFirewall {
        source: view.id.clone(),
    };
    let blocks = tx.settle_failures(blocks, "network.off_what", again);
    Screen {
        module: Module::Network,
        title: view.name.clone(),
        blocks,
    }
}

/// What a place of the network says when no firewall has its id.
#[must_use]
pub fn not_found(tx: &Texts) -> Screen {
    Screen {
        module: Module::Network,
        title: tx.t("nav.network"),
        blocks: vec![Block::Notice {
            title: String::new(),
            tone: Tone::Failed,
            text: tx.t("network.firewall_not_found"),
            detail: None,
            code: None,
        }],
    }
}
