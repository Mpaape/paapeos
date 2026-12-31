//! The textual equivalent of the diagram, also used in the terminal.
use super::{Block, Cell, Column, Module, Screen, Target, Texts, Tone};
use paapeos_core::shell::launcher::NetworkTab;
use paapeos_core::topology::Topology;

/// How many connections one page of the textual table holds.
pub const LINKS_PER_PAGE: usize = 50;

/// Full names and ports are kept here even when space on a diagram is short.
pub fn screen(tx: &Texts, map: &Topology, filtered: bool) -> Screen {
    screen_page(tx, map, filtered, 0)
}

/// [`screen`], with one page of the connections table (counted from zero).
pub fn screen_page(tx: &Texts, map: &Topology, filtered: bool, page: usize) -> Screen {
    let mut blocks = Vec::new();
    for source in &map.sources {
        if let Some(error) = source.section.failure() {
            blocks.push(tx.failed(source.source.clone(), error));
        }
    }
    let again = Target::Network {
        tab: NetworkTab::Map,
    };
    let mut blocks = tx.settle_failures(blocks, "topology.off_what", again);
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
            let start = (page * LINKS_PER_PAGE).min(map.links.len());
            let end = (start + LINKS_PER_PAGE).min(map.links.len());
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
                rows: map.links[start..end]
                    .iter()
                    .enumerate()
                    .map(|(i, l)| {
                        vec![
                            Cell::code(format!("{:02}", start + i + 1)),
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

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::Health;
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::topology::{Device, Layer, Link};
    use std::collections::BTreeSet;

    #[test]
    fn the_connections_table_is_paged() {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let map = Topology {
            devices: vec![Device {
                kind: "machine".into(),
                caption: "A".into(),
                sources: BTreeSet::new(),
                layers: BTreeSet::from([Layer::Physical]),
                name: "A".into(),
                address: None,
                role: None,
                runs: Vec::new(),
                health: Health::Up,
            }],
            links: (0..LINKS_PER_PAGE + 1)
                .map(|i| Link {
                    layer: Layer::Physical,
                    source: None,
                    from: "A".into(),
                    to: "B".into(),
                    from_port: Some((i + 1).to_string()),
                    to_port: None,
                    label: None,
                })
                .collect(),
            sources: Vec::new(),
        };
        let rows = |page: usize| {
            let screen = screen_page(&tx, &map, false, page);
            screen
                .blocks
                .iter()
                .find_map(|block| match block {
                    Block::Table { title, rows, .. } if *title == tx.t("topology.links") => {
                        Some(rows.clone())
                    }
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(rows(0).len(), LINKS_PER_PAGE);
        let second = rows(1);
        assert_eq!(second.len(), 1);
        assert_eq!(
            second[0][0],
            Cell::code(format!("{:02}", LINKS_PER_PAGE + 1))
        );
    }
}
