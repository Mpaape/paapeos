//! The textual equivalent of the diagram, also used in the terminal.
use super::{Block, Cell, Column, Module, Screen, Target, Texts, Tone};
use paapeos_core::shell::launcher::NetworkTab;
use paapeos_core::topology::Topology;

/// Full names and ports are kept here even when space on a diagram is short.
pub fn screen(tx: &Texts, map: &Topology, filtered: bool) -> Screen {
    let mut blocks = Vec::new();
    for source in &map.sources {
        if let Some(error) = source.section.failure() {
            blocks.push(tx.failed(source.source.clone(), error));
        }
    }
    let again = Target::Network {
        tab: NetworkTab::Map,
    };
    let blocks = tx.settle_failures(blocks, "topology.off_what", again);
    let columns = |keys: &[&str]| {
        keys.iter()
            .map(|key| {
                Column::text(if *key == "#" {
                    "#".to_owned()
                } else {
                    tx.t(key)
                })
            })
            .collect()
    };
    if map.devices.is_empty() {
        blocks.push(tx.note(
            tx.t("topology.devices"),
            if filtered {
                Tone::Empty
            } else {
                Tone::NotConfigured
            },
            if filtered {
                "topology.empty_layer"
            } else {
                "topology.empty"
            },
        ));
    } else {
        if map.links.is_empty() {
            blocks.push(tx.note(tx.t("topology.isolated"), Tone::Empty, "topology.unwired"));
        } else {
            blocks.push(Block::Table {
                title: tx.t("topology.links"),
                note: None,
                columns: columns(&[
                    "#",
                    "topology.from",
                    "topology.port",
                    "topology.to",
                    "topology.port",
                    "topology.label",
                    "topology.layer",
                    "infra.source",
                ]),
                rows: map
                    .links
                    .iter()
                    .enumerate()
                    .map(|(i, l)| {
                        vec![
                            Cell::code(format!("{:02}", i + 1)),
                            Cell::text(&l.from),
                            Cell::optional(l.from_port.as_deref()),
                            Cell::text(&l.to),
                            Cell::optional(l.to_port.as_deref()),
                            if l.source.is_some() {
                                Cell::text(
                                    tx.known("topology.edge", l.label.as_deref().unwrap_or("")),
                                )
                            } else {
                                Cell::optional(l.label.as_deref())
                            },
                            Cell::text(tx.known("topology.view", l.layer.slug())),
                            Cell::text(
                                l.source
                                    .clone()
                                    .unwrap_or_else(|| tx.t("topology.declared")),
                            ),
                        ]
                    })
                    .collect(),
            });
        }
        blocks.push(Block::Table {
            title: tx.t("topology.devices"),
            note: None,
            columns: columns(&[
                "infra.name",
                "cli.col.address",
                "cli.col.role",
                "topology.runs",
                "infra.state",
                "infra.source",
            ]),
            rows: map
                .devices
                .iter()
                .map(|d| {
                    vec![
                        Cell::text(&d.name),
                        Cell::optional(d.address.as_deref()),
                        Cell::text(
                            d.role
                                .clone()
                                .unwrap_or_else(|| tx.known("topology.kind", &d.kind)),
                        ),
                        Cell::Tags {
                            tags: d.runs.clone(),
                        },
                        tx.status_cell(d.health),
                        Cell::Tags {
                            tags: d
                                .sources
                                .iter()
                                .map(|s| {
                                    if s == "inventory" {
                                        tx.t("topology.declared")
                                    } else {
                                        s.clone()
                                    }
                                })
                                .collect(),
                        },
                    ]
                })
                .collect(),
        });
    }
    Screen {
        module: Module::Infra,
        title: tx.t("topology.title"),
        blocks,
    }
}
