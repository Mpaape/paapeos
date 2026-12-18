//! Read existing exporter observations in one instant query. No device
//! credentials, probes, neighbour discovery packets or arbitrary queries.
use super::Sample;
use paapeos_core::model::Health;
use paapeos_core::topology::{Entity, Layer, Relation};
use std::collections::HashMap;

pub(super) const QUERY: &str = r#"{__name__=~"node_uname_info|node_network_up|ifOperStatus|lldpRemSysName|lldpRemPortId|dot1qPvid|pve_guest_info|pve_storage_info|pve_up|libvirt_domain_info_state"} or node_systemd_unit_state{state="active",name=~".+\\.service"} == 1"#;

fn first<'a>(s: &'a Sample, labels: &[&str]) -> Option<&'a str> {
    labels
        .iter()
        .map(|key| s.label(key))
        .find(|v| !v.is_empty())
}

fn peer_key(s: &Sample) -> (&str, &str, &str, &str, &str) {
    (
        s.label("job"),
        s.label("instance"),
        s.label("lldpRemTimeMark"),
        s.label("lldpRemLocalPortNum"),
        s.label("lldpRemIndex"),
    )
}

fn state(value: f64) -> Health {
    match value {
        1.0 => Health::Up,
        0.0 => Health::Down,
        _ => Health::Unknown,
    }
}

pub(super) fn build(samples: &[Sample]) -> Vec<Relation> {
    let mut hosts = HashMap::new();
    let mut guests = HashMap::new();
    let mut ports = HashMap::new();
    for s in samples {
        let target = s.label("instance");
        match s.label("__name__") {
            "node_uname_info" if !s.label("nodename").is_empty() => {
                hosts.insert((s.label("job"), target), s.label("nodename"));
            }
            "pve_up" => {
                guests.insert((s.label("job"), target, s.label("id")), state(s.value));
            }
            "lldpRemPortId"
                if !s.label("lldpRemIndex").is_empty()
                    && !s.label("lldpRemLocalPortNum").is_empty() =>
            {
                ports.insert(peer_key(s), s.label("lldpRemPortId"));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in samples {
        let target = s.label("instance");
        let host = first(s, &["nodename", "sysName", "hypervisor"])
            .or_else(|| hosts.get(&(s.label("job"), target)).copied())
            .unwrap_or(target);
        if host.is_empty() {
            continue;
        }
        let metric = s.label("__name__");
        match metric {
            "node_network_up" | "ifOperStatus" => {
                let Some(port) = first(s, &["ifName", "ifDescr", "device", "ifIndex"]) else {
                    continue;
                };
                let status = if metric == "node_network_up" {
                    state(s.value)
                } else {
                    match s.value {
                        1.0 => Health::Up,
                        2.0 | 6.0 | 7.0 => Health::Down,
                        _ => Health::Unknown,
                    }
                };
                out.push(Relation::new(
                    Layer::Physical,
                    Entity::host(host),
                    Entity::new("interface", host, port).state(status),
                    "interface",
                ));
            }
            "lldpRemSysName" => {
                let remote = s.label("lldpRemSysName");
                if remote.is_empty() || remote == host {
                    continue;
                }
                let mut r = Relation::new(
                    Layer::Physical,
                    Entity::host(host),
                    Entity::host(remote),
                    "LLDP",
                );
                r.ports = [
                    first(s, &["lldpLocPortId", "lldpRemLocalPortNum"]).map(str::to_owned),
                    first(s, &["lldpRemPortId"])
                        .or_else(|| ports.get(&peer_key(s)).copied())
                        .filter(|p| !p.is_empty())
                        .map(str::to_owned),
                ];
                out.push(r);
            }
            "dot1qPvid" if s.value.fract() == 0.0 && (1.0..=4094.0).contains(&s.value) => {
                let mut edge = Relation::new(
                    Layer::Logical,
                    Entity::host(host),
                    Entity::new("vlan", host, format!("VLAN {}", s.value)),
                    "PVID",
                );
                edge.ports[0] = first(s, &["ifName", "dot1dBasePort"]).map(str::to_owned);
                out.push(edge);
            }
            "node_systemd_unit_state" if s.value == 1.0 && !s.label("name").is_empty() => {
                out.push(Relation::new(
                    Layer::Applications,
                    Entity::host(host),
                    Entity::new("daemon", host, s.label("name")).state(Health::Up),
                    "runs",
                ));
            }
            "pve_guest_info" | "pve_storage_info" => {
                let node = s.label("node");
                let id = s.label("id");
                if node.is_empty() || id.is_empty() {
                    continue;
                }
                let (layer, kind, label) = match (metric, s.label("type")) {
                    ("pve_storage_info", _) => (Layer::Storage, "datastore", "storage"),
                    (_, "qemu") => (Layer::Compute, "virtual_machine", "runs"),
                    (_, "lxc") => (Layer::Compute, "container", "runs"),
                    _ => continue,
                };
                let health = guests
                    .get(&(s.label("job"), target, id))
                    .copied()
                    .unwrap_or(Health::Unknown);
                let name = first(s, &["name", "storage"]).unwrap_or(id);
                out.push(Relation::new(
                    layer,
                    Entity::host(node),
                    Entity::new(kind, format!("{target}/{id}"), name).state(health),
                    label,
                ));
            }
            "libvirt_domain_info_state" if !s.label("domain").is_empty() => {
                let health = match s.value {
                    1.0 => Health::Up,
                    5.0 | 6.0 => Health::Down,
                    3.0 | 7.0 => Health::Degraded,
                    _ => Health::Unknown,
                };
                out.push(Relation::new(
                    Layer::Compute,
                    Entity::host(host),
                    Entity::new("virtual_machine", host, s.label("domain")).state(health),
                    "runs",
                ));
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
#[test]
fn only_neighbour_reports_create_cables_and_guests_have_owners() {
    use serde_json::json;
    let data = json!({"status":"success","data":{"result":[
        {"metric":{"__name__":"lldpRemSysName","instance":"edge","lldpRemLocalPortNum":"7","lldpRemIndex":"3","lldpRemSysName":"server"},"value":[0,"1"]},
        {"metric":{"__name__":"lldpRemPortId","instance":"edge","lldpRemLocalPortNum":"7","lldpRemIndex":"3","lldpRemPortId":"eth0"},"value":[0,"1"]},
        {"metric":{"__name__":"ifOperStatus","instance":"edge","ifName":"lan"},"value":[0,"2"]},
        {"metric":{"__name__":"dot1qPvid","instance":"edge","ifName":"lan"},"value":[0,"30"]},
        {"metric":{"__name__":"pve_guest_info","instance":"lab","name":"vm","id":"qemu/10","type":"qemu","node":"server"},"value":[0,"1"]},
        {"metric":{"__name__":"pve_up","instance":"lab","id":"qemu/10"},"value":[0,"0"]},
        {"metric":{"__name__":"libvirt_domain_info_state","instance":"server","domain":"guest"},"value":[0,"1"]}
    ]}});
    let edges = build(&super::parse_vector(&data).unwrap());
    assert_eq!(edges.len(), 5);
    assert_eq!(edges[0].ports, [Some("7".into()), Some("eth0".into())]);
    assert_eq!(edges[1].to.health, Health::Down);
    assert_eq!(edges[2].to.name, "VLAN 30");
    assert_eq!(edges[3].to.health, Health::Down);
    assert_eq!(edges[4].from.name, "server");
}
