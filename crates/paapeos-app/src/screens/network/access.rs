//! Ways into the lab from outside on the Network screen: a row each, and a
//! place each with its devices, whether it can work and the enrol form.

use super::super::Texts;
use paapeos_core::model::{time, Health, Module};
use paapeos_core::network::access::{AccessKind, Enrolment, ProbeIssue};
use paapeos_core::network::action::NetworkForm;
use paapeos_core::network::{AccessView, NetworkAction, Peer, Probe};
use paapeos_core::presentation::ui::{
    Block, Cell, Column, Command, Fact, Field, FieldKind, Screen, Target, Tone,
};
use paapeos_core::Section;

/// How many devices of `views` are connected now.
#[must_use]
pub fn connected(views: &[AccessView]) -> u64 {
    views
        .iter()
        .filter_map(|view| view.peers.ready())
        .flatten()
        .filter(|peer| peer.online == Some(true))
        .count() as u64
}

fn kind(tx: &Texts, kind: AccessKind) -> String {
    tx.t(match kind {
        AccessKind::Mesh => "network.kind_mesh",
        AccessKind::Tunnel => "network.kind_tunnel",
        AccessKind::Overlay => "network.kind_overlay",
        AccessKind::Onion => "network.kind_onion",
        _ => "network.unknown",
    })
}

/// One issue of a probe, in plain words.
fn issue(tx: &Texts, issue: &ProbeIssue) -> String {
    match issue {
        ProbeIssue::NoEndpoint => tx.t("network.issue_no_endpoint"),
        ProbeIssue::Unresolved { host } => tx.t("network.issue_unresolved").replace("{host}", host),
        ProbeIssue::PrivateAddress { address } => {
            tx.t("network.issue_private").replace("{address}", address)
        }
        ProbeIssue::SharedNat { address } => tx
            .t("network.issue_shared_nat")
            .replace("{address}", address),
        ProbeIssue::NotRoutable { address } => tx
            .t("network.issue_not_routable")
            .replace("{address}", address),
        ProbeIssue::Unreachable { detail } => tx
            .t("network.issue_unreachable")
            .replace("{detail}", detail),
        _ => tx.t("network.unknown"),
    }
}

fn probe_cell(tx: &Texts, probe: &Section<Probe>) -> Cell {
    match probe {
        Section::Ready(probe) if probe.works => Cell::Status {
            health: Health::Up,
            label: tx.t("network.reachable"),
        },
        Section::Ready(probe) => Cell::Warning {
            text: probe
                .issues
                .first()
                .map_or_else(|| tx.t("network.unknown"), |first| issue(tx, first)),
        },
        Section::NotConfigured => Cell::Empty,
        Section::Failed(error) => Cell::Warning {
            text: error.message.clone(),
        },
    }
}

/// The hero when only ways in are configured: how many devices are in.
#[must_use]
pub fn hero(tx: &Texts, views: &[AccessView]) -> Block {
    let count = connected(views);
    Block::Hero {
        eyebrow: tx.t("network.access"),
        headline: tx.count("network.devices_connected", count),
        health: Health::Up,
        facts: Vec::new(),
    }
}

/// The fact the filters' hero adds for the ways in.
#[must_use]
pub fn fact(tx: &Texts, views: &[AccessView]) -> Fact {
    Fact {
        value: connected(views).to_string(),
        label: tx.t("network.connected_devices"),
    }
}

/// A row per way in.
#[must_use]
pub fn table(tx: &Texts, views: &[AccessView]) -> Block {
    Block::Table {
        title: tx.t("network.access"),
        note: Some(tx.t("network.access_note")),
        columns: vec![
            Column::text(tx.t("infra.name")),
            Column::text(tx.t("network.kind")),
            Column::number(tx.t("network.connected_devices")),
            Column::text(tx.t("network.from_outside")),
        ],
        rows: views
            .iter()
            .map(|view| {
                let devices = match &view.peers {
                    Section::Ready(peers) => Cell::text(format!(
                        "{} / {}",
                        peers.iter().filter(|p| p.online == Some(true)).count(),
                        peers.len()
                    )),
                    Section::Failed(error) => Cell::Warning {
                        text: error.message.clone(),
                    },
                    Section::NotConfigured => Cell::Empty,
                };
                vec![
                    Cell::Open {
                        text: view.name.clone(),
                        target: Target::NetworkAccess {
                            source: view.id.clone(),
                        },
                    },
                    Cell::text(kind(tx, view.kind)),
                    devices,
                    probe_cell(tx, &view.probe),
                ]
            })
            .collect(),
    }
}

fn peer_row(tx: &Texts, source: &str, peer: &Peer, may_act: bool) -> Vec<Cell> {
    let state = match (peer.enabled, peer.online) {
        (false, _) => Cell::Status {
            health: Health::Down,
            label: tx.t("network.peer_off"),
        },
        (true, Some(true)) => Cell::Status {
            health: Health::Up,
            label: tx.t("network.peer_online"),
        },
        (true, _) => Cell::Status {
            health: Health::Unknown,
            label: tx.t("network.peer_away"),
        },
    };
    let mut row = vec![
        Cell::text(peer.name.as_str()),
        peer.owner.as_deref().map_or(Cell::Empty, Cell::text),
        Cell::code(peer.addresses.join(" ")),
        state,
        peer.last_seen
            .map_or(Cell::Empty, |at| Cell::text(time::rfc3339(at))),
    ];
    if may_act {
        row.push(Cell::Command {
            label: tx.t("network.revoke"),
            command: Command::Network {
                act: NetworkAction::RevokePeer {
                    source: source.to_string(),
                    peer: peer.id.clone(),
                },
            },
        });
    }
    row
}

/// The place of one way in: whether it can work from outside, its
/// devices, and, for an operator when the owner allows it, the enrol form.
#[must_use]
pub fn place(tx: &Texts, view: &AccessView, may_act: bool, remote_access: bool) -> Screen {
    let mut blocks = vec![Block::Hero {
        eyebrow: view.name.clone(),
        headline: tx.count(
            "network.devices_connected",
            connected(std::slice::from_ref(view)),
        ),
        health: Health::Up,
        facts: Vec::new(),
    }];
    blocks.push(match &view.probe {
        Section::Ready(probe) if probe.works => Block::Notice {
            title: tx.t("network.from_outside"),
            tone: Tone::Good,
            text: tx.t("network.probe_works"),
            detail: Some(tx.t("network.probe_firewall")),
            code: None,
        },
        Section::Ready(probe) => Block::Notice {
            title: tx.t("network.from_outside"),
            tone: Tone::Failed,
            text: tx.t("network.probe_fails"),
            detail: Some(
                probe
                    .issues
                    .iter()
                    .map(|found| issue(tx, found))
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            code: None,
        },
        Section::NotConfigured => {
            tx.note(tx.t("network.from_outside"), Tone::Empty, "common.empty")
        }
        Section::Failed(error) => tx.failed(tx.t("network.from_outside"), error),
    });
    let mut columns = vec![
        Column::text(tx.t("infra.name")),
        Column::text(tx.t("network.owner")),
        Column::text(tx.t("network.address")),
        Column::text(tx.t("infra.state")),
        Column::text(tx.t("network.last_seen")),
    ];
    if may_act {
        columns.push(Column::text(String::new()));
    }
    blocks.push(match &view.peers {
        Section::Ready(peers) if peers.is_empty() => tx.empty(tx.t("network.devices")),
        Section::Ready(peers) => Block::Table {
            title: tx.t("network.devices"),
            note: None,
            columns,
            rows: peers
                .iter()
                .map(|peer| peer_row(tx, &view.id, peer, may_act))
                .collect(),
        },
        Section::NotConfigured => tx.empty(tx.t("network.devices")),
        Section::Failed(error) => tx.failed(tx.t("network.devices"), error),
    });
    if may_act && remote_access {
        blocks.push(Block::Form {
            title: tx.t("network.enrol"),
            note: Some(tx.t("network.enrol_note")),
            command: Command::NetworkForm {
                source: view.id.clone(),
                form: NetworkForm::EnrolDevice,
            },
            fields: vec![Field {
                name: "device".into(),
                label: tx.t("network.device_name"),
                kind: FieldKind::Text,
                required: true,
                value: String::new(),
                hint: Some(tx.t("network.device_name_hint")),
                error: None,
                group: None,
            }],
            submit: tx.t("network.enrol_submit"),
            error: None,
        });
    } else if may_act {
        blocks.push(Block::Notice {
            title: tx.t("network.enrol"),
            tone: Tone::NotConfigured,
            text: tx.t("network.enrol_off"),
            detail: None,
            code: Some("[network]\nremote_access = true".into()),
        });
    }
    Screen {
        module: Module::Network,
        title: view.name.clone(),
        blocks,
    }
}

/// What a new device's configuration looks like, shown once.
#[must_use]
pub fn enrolled(tx: &Texts, enrolment: &Enrolment) -> Screen {
    Screen {
        module: Module::Network,
        title: tx.t("network.enrol"),
        blocks: vec![Block::Secret {
            title: tx
                .t("network.enrolled")
                .replace("{device}", &enrolment.device),
            note: tx.t(match enrolment.format {
                paapeos_core::network::access::ConfigFormat::WireguardFile => {
                    "network.enrolled_file"
                }
                _ => "network.enrolled_command",
            }),
            text: enrolment.config.clone(),
            qr: true,
        }],
    }
}

/// What a place of the network says when no way in has its id.
#[must_use]
pub fn not_found(tx: &Texts) -> Screen {
    Screen {
        module: Module::Network,
        title: tx.t("nav.network"),
        blocks: vec![Block::Notice {
            title: String::new(),
            tone: Tone::Failed,
            text: tx.t("network.access_not_found"),
            detail: None,
            code: None,
        }],
    }
}
