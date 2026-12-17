//! Join exact device names, keeping devices even when a source is down.

use crate::{Infra, Service};
use paapeos_core::config::Config;
use paapeos_core::model::Health;
use paapeos_core::service::ServiceInfo;
use paapeos_core::topology::{Device, Topology};
use std::collections::BTreeMap;

impl Service {
    /// The infrastructure map, using the same cached observations as Infra.
    pub async fn topology(&self, config: &Config) -> Topology {
        assemble(config, self.registry(), self.infra().await)
    }
}

fn assemble(config: &Config, services: &[ServiceInfo], infra: Infra) -> Topology {
    let mut devices = BTreeMap::new();
    for host in &config.inventory {
        devices.insert(
            host.name.clone(),
            Device {
                kind: "machine".into(),
                caption: host.name.clone(),
                sources: Default::default(),
                layers: Default::default(),
                name: host.name.clone(),
                role: host.role.clone(),
                address: host.address.clone(),
                runs: host.runs.clone(),
                health: Health::Unknown,
            },
        );
    }
    let mut observe = |name: &str, up: bool, role: Option<String>| {
        let state = if up { Health::Up } else { Health::Down };
        let d = devices.entry(name.to_owned()).or_insert_with(|| Device {
            kind: "machine".into(),
            caption: name.to_owned(),
            sources: Default::default(),
            layers: Default::default(),
            name: name.to_owned(),
            address: None,
            role: None,
            runs: Vec::new(),
            health: Health::Unknown,
        });
        d.health = if d.health == Health::Unknown {
            state
        } else {
            d.health.worst(state)
        };
        if d.role.is_none() {
            d.role = role;
        }
    };
    if let Some(machines) = infra.machines.ready() {
        for m in machines {
            observe(&m.name, m.up, None);
        }
    }
    if let Some(nodes) = infra.nodes.ready() {
        for n in nodes {
            observe(
                &n.name,
                n.ready,
                (!n.roles.is_empty()).then(|| n.roles.join(", ")),
            );
        }
    }
    for service in services {
        if let Some(d) = service
            .runs_on
            .as_ref()
            .and_then(|name| devices.get_mut(name))
        {
            if !d.runs.contains(&service.name) {
                d.runs.push(service.name.clone());
            }
        }
    }
    Topology {
        devices: devices.into_values().collect(),
        links: config.topology.links.clone(),
        sources: infra
            .sources
            .into_iter()
            .filter(|s| matches!(s.part.as_str(), "nodes" | "machines"))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::{model::ClusterNode, section::SourceOutcome, Section};

    #[test]
    fn observations_do_not_create_links_or_hide_failures() {
        let config = Config::from_toml(
            r#"
            [[inventory]]
            name = "edge"
            role = "router"
            [[inventory]]
            name = "host"
            [[topology.links]]
            from = "edge"
            to = "host"
        "#,
        )
        .unwrap();
        let node = |name: &str, ready| ClusterNode {
            name: name.into(),
            ready,
            roles: vec!["worker".into()],
            version: String::new(),
        };
        let infra = Infra {
            machines: Section::Failed("offline".into()),
            nodes: Section::Ready(vec![
                node("host", false),
                node("host", true),
                node("other", true),
            ]),
            jobs: Section::NotConfigured,
            workloads: Section::NotConfigured,
            sources: vec![SourceOutcome {
                source: "metrics".into(),
                part: "machines".into(),
                section: Section::Failed("offline".into()),
            }],
        };
        let mut map = assemble(&config, &[], infra);
        assert_eq!(map.sources[0].section.error(), Some("offline"));
        assert_eq!(map.devices.len(), 3);
        assert_eq!(map.devices[0].health, Health::Unknown);
        assert_eq!(map.devices[1].health, Health::Down);
        assert_eq!(map.devices[2].health, Health::Up);
        assert!(!map.focus("missing"));
        assert!(map.focus("host"));
        assert_eq!(map.devices.len(), 2);
        assert_eq!(map.links.len(), 1);
    }
}
