//! A single, read-only graph over the existing service registry, agent
//! snapshots and observations. No new targets are contacted from this layer.

use crate::detect::{Detected, Place};
use crate::{section, Infra, Service, Storage};
use futures::future::join_all;
use paapeos_core::config::Config;
use paapeos_core::model::{time, App, DnsOutcome, Health};
use paapeos_core::network::{Lease, LocalRecord};
use paapeos_core::pool::{Connectivity, InterfaceAddress};
use paapeos_core::section::SourceOutcome;
use paapeos_core::service::ServiceInfo;
use paapeos_core::topology::{Device, Entity, Layer, Link, Relation, Topology};
use paapeos_core::whereabouts::Seen;
use paapeos_core::Section;
use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct Batch {
    pub(crate) id: String,
    pub(crate) part: &'static str,
    pub(crate) rows: Section<Vec<Relation>>,
}

/// What the sources said at one reading: their relations, and where the
/// programs of each cluster are.
#[derive(Clone, Default)]
pub(super) struct Discovered {
    pub(crate) batches: Vec<Batch>,
    pub(crate) clusters: Vec<(String, Arc<Seen>)>,
    /// Whether a cluster that names its programs did not answer.
    pub(crate) silent: bool,
}

impl Service {
    /// Supplemental provider reads share the same expiry and concurrency
    /// behaviour as Infra. No query logs, workload logs or service secrets.
    pub(crate) async fn discover(&self) -> Discovered {
        let p = &self.providers;
        let machine = join_all(p.machines.iter().map(|s| async {
            Batch {
                id: s.source.clone(),
                part: "hardware",
                rows: section(Some(s.relations()), self.limit).await,
            }
        }));
        let clusters = join_all(p.cluster.iter().map(|s| async {
            let (rows, seen) = match section(Some(s.sight()), self.limit).await {
                Section::Ready(sight) => (Section::Ready(sight.relations), Some(sight.seen)),
                Section::Failed(error) => (Section::Failed(error), None),
                Section::NotConfigured => (Section::NotConfigured, None),
            };
            let batch = Batch {
                id: s.source.clone(),
                part: "placement",
                rows,
            };
            let silent = seen.is_none() && s.names_programs();
            (
                batch,
                (seen.map(|seen| (s.source.clone(), Arc::new(seen))), silent),
            )
        }));
        let filters = join_all(p.filters.iter().map(|s| async {
            let (leases, records) = tokio::join!(
                section(Some(s.port.leases()), self.limit),
                section(Some(s.port.records()), self.limit)
            );
            [
                lease_batch(&s.id, leases),
                Batch {
                    id: s.id.clone(),
                    part: "records",
                    rows: convert(records, record),
                },
            ]
        }));
        let firewalls = join_all(p.firewalls.iter().map(|s| async {
            lease_batch(&s.id, section(Some(s.port.leases()), self.limit).await)
        }));
        let (mut rows, clusters, filters, firewalls) =
            tokio::join!(machine, clusters, filters, firewalls);
        let (placed, clusters): (Vec<Batch>, Vec<_>) = clusters.into_iter().unzip();
        rows.extend(placed);
        rows.extend(filters.into_iter().flatten());
        rows.extend(firewalls);
        // A host that leads to what this caller is not given (ADR 49).
        let kept = |entity: &Entity| entity.kind != "machine" && self.withholds_host(&entity.name);
        for batch in &mut rows {
            if let Section::Ready(found) = &mut batch.rows {
                found.retain(|row| !kept(&row.from) && !kept(&row.to));
            }
        }
        Discovered {
            batches: rows,
            silent: clusters.iter().any(|(_, silent)| *silent),
            clusters: clusters.into_iter().filter_map(|(seen, _)| seen).collect(),
        }
    }

    /// All views are projections of one graph. Reuse the same cached data
    /// shown by the existing screens and refresh independent inputs together.
    pub async fn topology(&self, config: &Config) -> Topology {
        let (infra, apps, storage, dns, extra, detected, pool) = tokio::join!(
            self.infra(),
            self.listed_apps(),
            self.storage(),
            self.dns_cache.get(|| self.compare_dns()),
            self.caches.relations.get(|| self.discover()),
            self.detected(),
            async {
                match self.pool() {
                    Some(pool) => Some(pool.machines().await),
                    None => None,
                }
            }
        );
        let mut graph = Graph::base(config, infra);
        graph.storage(storage);
        for batch in extra.batches {
            graph.batch(batch);
        }
        if let Some(result) = pool {
            match result {
                Ok(list) => {
                    for view in list.machines {
                        let m = view.machine;
                        let state = match view.connectivity {
                            Connectivity::Online => Health::Up,
                            Connectivity::Stale => Health::Degraded,
                            Connectivity::Offline => Health::Down,
                            _ => Health::Unknown,
                        };
                        let host = Entity::host(&m.name).state(state);
                        let d = graph.node("pool", Layer::Compute, &host);
                        d.layers.insert(Layer::Physical);
                        d.runs.push(format!(
                            "{} · {} · {} CPU · {} MiB RAM",
                            m.os.slug(),
                            m.arch.slug(),
                            m.cpu_cores,
                            m.memory_bytes >> 20
                        ));
                        for gpu in &m.gpus {
                            graph.edge(
                                "pool",
                                Relation::new(
                                    Layer::Physical,
                                    host.clone(),
                                    Entity::new(
                                        "gpu",
                                        &m.name,
                                        format!("{} ({})", gpu.name, gpu.id),
                                    ),
                                    "GPU",
                                ),
                            );
                        }
                        if let Some(sample) = m.sample {
                            for interface in sample.interfaces {
                                graph.interface(&m.name, &interface);
                            }
                        }
                    }
                }
                Err(_) => graph.failure("pool", "machines", "pool unavailable".into()),
            }
        }
        graph.measured(&detected);
        graph.services(self.registry());
        match apps {
            Section::Ready(apps) => {
                for app in apps {
                    graph.application(&app);
                }
            }
            Section::Failed(error) => graph.failure("apps", "apps", error),
            Section::NotConfigured => {}
        }
        match dns {
            Section::Ready(data) => {
                for name in data.names {
                    for answer in name.answers {
                        if let DnsOutcome::Addresses(ips) = answer.outcome {
                            for ip in ips {
                                if let Ok(ip) = ip.parse::<IpAddr>() {
                                    graph.edge(&answer.resolver, resolve(&name.name, ip));
                                }
                            }
                        }
                    }
                }
            }
            Section::Failed(error) => graph.failure("dns", "dns", error),
            Section::NotConfigured => {}
        }
        self.explained(graph.finish()).await
    }
}

fn convert<T>(
    section: Section<Vec<T>>,
    f: impl Fn(T) -> Option<Relation>,
) -> Section<Vec<Relation>> {
    match section {
        Section::Ready(values) => Section::Ready(values.into_iter().filter_map(f).collect()),
        Section::Failed(err) => Section::Failed(err),
        Section::NotConfigured => Section::NotConfigured,
    }
}

fn address(ip: IpAddr) -> Entity {
    Entity::new("address", "", ip.to_string())
}
fn hostname(name: &str) -> Entity {
    Entity::new("dns", "", name.trim_end_matches('.').to_ascii_lowercase())
}
fn resolve(name: &str, ip: IpAddr) -> Relation {
    Relation::new(Layer::Logical, hostname(name), address(ip), "DNS")
}
fn record(r: LocalRecord) -> Option<Relation> {
    Some(resolve(&r.name, r.answer.parse().ok()?))
}
fn lease_batch(id: &str, leases: Section<Vec<Lease>>) -> Batch {
    let now = time::now_unix();
    Batch {
        id: id.into(),
        part: "leases",
        rows: convert(leases, |lease| {
            if lease.expires.is_some_and(|end| end <= now) {
                return None;
            }
            let ip = lease.address.parse::<IpAddr>().ok()?;
            let name = lease
                .host
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| ip.to_string());
            // A client-supplied hostname is not proof that this is an agent
            // or an inventory machine with that name.
            Some(Relation::new(
                Layer::Logical,
                Entity::new("lease", ip.to_string(), name),
                address(ip),
                "DHCP",
            ))
        }),
    }
}

/// Joined vectors keep source order and report each contribution's length.
fn tagged<'a, T>(
    section: &'a Section<Vec<T>>,
    sources: &'a [SourceOutcome],
    part: &'a str,
) -> impl Iterator<Item = (&'a str, &'a T)> {
    let ids = sources
        .iter()
        .filter(move |s| s.part == part)
        .flat_map(|s| {
            std::iter::repeat_n(s.source.as_str(), s.section.ready().copied().unwrap_or(0))
        });
    ids.chain(std::iter::repeat(part))
        .zip(section.ready().into_iter().flatten())
}

// The provider and both ports are part of the identity. Parallel
// connections and corroborating observations from other sources survive.
type EdgeKey = (String, Layer, String, String, String, [Option<String>; 2]);

#[derive(Default)]
struct Graph {
    devices: BTreeMap<String, Device>,
    links: Vec<Link>,
    seen: BTreeSet<EdgeKey>,
    sources: Vec<SourceOutcome>,
}

fn segment(value: &str) -> String {
    value.replace('%', "%25").replace('/', "%2F")
}

impl Graph {
    fn node(&mut self, source: &str, layer: Layer, entity: &Entity) -> &mut Device {
        let name = &entity.name;
        let key = match entity.kind {
            "machine" => name.clone(),
            "dns" => format!("dns:{}", name.trim_end_matches('.').to_ascii_lowercase()),
            "address" | "subnet" => format!("{}:{name}", entity.kind),
            _ => format!(
                "{}:{}/{}/{}",
                entity.kind,
                segment(source),
                segment(&entity.scope),
                segment(name)
            ),
        };
        let d = self.devices.entry(key.clone()).or_insert_with(|| Device {
            kind: entity.kind.into(),
            caption: name.clone(),
            sources: BTreeSet::new(),
            layers: BTreeSet::new(),
            name: key.clone(),
            address: None,
            role: None,
            runs: Vec::new(),
            health: Health::Unknown,
        });
        d.sources.insert(source.to_owned());
        d.layers.insert(layer);
        if entity.health != Health::Unknown {
            d.health = if d.health == Health::Unknown {
                entity.health
            } else {
                d.health.worst(entity.health)
            };
        }
        d
    }

    fn edge(&mut self, source: &str, r: Relation) {
        if r.from.name.trim().is_empty() || r.to.name.trim().is_empty() {
            return;
        }
        let from = self.node(source, r.layer, &r.from).name.clone();
        let to = self.node(source, r.layer, &r.to).name.clone();
        if from == to {
            return;
        }
        if self.seen.insert((
            source.into(),
            r.layer,
            from.clone(),
            to.clone(),
            r.label.clone(),
            r.ports.clone(),
        )) {
            let [from_port, to_port] = r.ports;
            self.links.push(Link {
                from,
                to,
                from_port,
                to_port,
                source: Some(source.into()),
                layer: r.layer,
                label: Some(r.label),
            });
        }
    }

    fn failure(&mut self, id: &str, part: &str, error: paapeos_core::section::Failure) {
        self.sources.push(SourceOutcome {
            source: id.into(),
            part: part.into(),
            section: Section::Failed(error),
        });
    }

    fn batch(&mut self, batch: Batch) {
        match batch.rows {
            Section::Ready(rows) => {
                self.sources.push(SourceOutcome {
                    source: batch.id.clone(),
                    part: batch.part.into(),
                    section: Section::Ready(rows.len()),
                });
                for r in rows {
                    self.edge(&batch.id, r);
                }
            }
            Section::Failed(error) => self.failure(&batch.id, batch.part, error),
            Section::NotConfigured => {}
        }
    }

    fn base(config: &Config, infra: Infra) -> Self {
        let mut g = Self::default();
        for l in &config.topology.links {
            for endpoint in [&l.from, &l.to] {
                g.node("inventory", l.layer, &Entity::host(endpoint));
            }
            g.links.push(l.clone());
        }
        for host in &config.inventory {
            let id = &host.name;
            let d = g.node("inventory", Layer::Physical, &Entity::host(id));
            d.role = host.role.clone();
            d.address = host.address.clone();
            d.runs = host.runs.clone();
            if let Some(ip) = host.address.as_deref().and_then(|s| s.parse().ok()) {
                g.edge(
                    "inventory",
                    Relation::new(Layer::Logical, Entity::host(id), address(ip), "IP"),
                );
            }
            for name in &host.runs {
                g.edge(
                    "inventory",
                    Relation::new(
                        Layer::Applications,
                        Entity::host(id),
                        Entity::new("application", id, name),
                        "runs",
                    ),
                );
            }
        }
        for (source, m) in tagged(&infra.machines, &infra.sources, "machines") {
            let host = Entity::host(&m.name).state(if m.up { Health::Up } else { Health::Down });
            g.node(source, Layer::Physical, &host);
            // The scrape target may be a proxy. It is not proof of a NIC.
        }
        for (source, n) in tagged(&infra.nodes, &infra.sources, "nodes") {
            let d = g.node(
                source,
                Layer::Compute,
                &Entity::host(&n.name).state(if n.ready { Health::Up } else { Health::Down }),
            );
            if d.role.is_none() && !n.roles.is_empty() {
                d.role = Some(n.roles.join(", "));
            }
        }
        for w in infra.workloads.ready().into_iter().flatten() {
            let item = Entity::new(w.kind.as_str(), &w.scope, &w.name).state(w.health());
            g.node(&w.source, Layer::Compute, &item);
        }
        g.sources
            .extend(infra.sources.into_iter().filter(|s| s.part != "jobs"));
        g
    }

    fn services(&mut self, services: &[ServiceInfo]) {
        for service in services {
            let item = Entity::new("registered", "", &service.name);
            if let Some(location) = service.runs_on.as_ref() {
                let from = if let Some(d) = self
                    .devices
                    .get_mut(location)
                    .filter(|d| d.kind == "machine")
                {
                    if !d.runs.contains(&service.name) {
                        d.runs.push(service.name.clone());
                    }
                    Entity::host(location)
                } else {
                    Entity::new("location", "", location)
                };
                self.edge(
                    &service.id,
                    Relation::new(Layer::Applications, from, item.clone(), "runs"),
                );
            }
            if let Some(target) = service.url.as_deref().and_then(endpoint) {
                self.edge(
                    &service.id,
                    Relation::new(Layer::Applications, item, target, "endpoint"),
                );
            }
        }
    }

    fn application(&mut self, app: &App) {
        let item = Entity::new("application", &app.category, &app.name).state(app.health);
        if let Some(target) = endpoint(&app.url) {
            self.edge(
                "apps",
                Relation::new(Layer::Applications, item, target, "endpoint"),
            );
        } else {
            self.node("apps", Layer::Applications, &item);
        }
    }

    fn interface(&mut self, host: &str, i: &InterfaceAddress) {
        if !i.valid() {
            return;
        }
        let nic = Entity::new("interface", host, &i.name);
        let ip = address(i.address);
        self.edge(
            "pool",
            Relation::new(
                Layer::Physical,
                Entity::host(host),
                nic.clone(),
                "interface",
            ),
        );
        self.edge(
            "pool",
            Relation::new(Layer::Logical, Entity::host(host), ip.clone(), &i.name),
        );
        self.edge("pool", Relation::new(Layer::Logical, nic, ip.clone(), "IP"));
        let prefix = i.prefix;
        let network = match i.address {
            IpAddr::V4(v) => IpAddr::V4(Ipv4Addr::from(
                u32::from(v) & u32::MAX.checked_shl(u32::from(32 - prefix)).unwrap_or(0),
            )),
            IpAddr::V6(v) => IpAddr::V6(Ipv6Addr::from(
                u128::from(v) & u128::MAX.checked_shl(u32::from(128 - prefix)).unwrap_or(0),
            )),
        };
        self.edge(
            "pool",
            Relation::new(
                Layer::Logical,
                Entity::new("subnet", "", format!("{network}/{prefix}")),
                ip,
                "CIDR",
            ),
        );
    }

    fn storage(&mut self, data: Storage) {
        for (s, d) in tagged(&data.disks, &data.sources, "disks") {
            self.edge(
                s,
                Relation::new(
                    Layer::Storage,
                    Entity::host(&d.machine),
                    Entity::new("disk", &d.machine, &d.device).state(d.health()),
                    "disk",
                ),
            );
        }
        for (s, p) in tagged(&data.pools, &data.sources, "pools") {
            self.edge(
                s,
                Relation::new(
                    Layer::Storage,
                    Entity::host(&p.machine),
                    Entity::new("pool", &p.machine, &p.name).state(p.health()),
                    "pool",
                ),
            );
        }
        for (s, fs) in tagged(&data.filesystems, &data.sources, "filesystems") {
            self.edge(
                s,
                Relation::new(
                    Layer::Storage,
                    Entity::host(&fs.machine),
                    Entity::new("filesystem", &fs.machine, &fs.mountpoint),
                    &fs.fstype,
                ),
            );
        }
        for (s, c) in tagged(&data.claims, &data.sources, "claims") {
            let claim = Entity::new("claim", &c.namespace, &c.name).state(c.health());
            self.node(s, Layer::Storage, &claim);
            if let Some(volume) = &c.volume {
                self.edge(
                    s,
                    Relation::new(
                        Layer::Storage,
                        claim,
                        Entity::new("volume", "", volume),
                        "bound",
                    ),
                );
            }
        }
        for (s, v) in tagged(&data.volumes, &data.sources, "volumes") {
            let volume = Entity::new("volume", "", &v.name);
            self.node(s, Layer::Storage, &volume);
            if let (Some(ns), Some(claim)) = (&v.namespace, &v.claim) {
                self.edge(
                    s,
                    Relation::new(
                        Layer::Storage,
                        Entity::new("claim", ns, claim),
                        volume,
                        "bound",
                    ),
                );
            }
        }
        self.sources.extend(data.sources);
    }

    /// Where the network measured each device to be joined (ADR 94): the
    /// points where its branches meet, and what is at each. Of what is not
    /// known, nothing.
    fn measured(&mut self, detected: &Detected) {
        const SOURCE: &str = "measured";
        for network in &detected.networks {
            let before = self.links.len();
            let point = |at: usize| Entity::new("meeting", &network.prefix, (at + 1).to_string());
            for (at, one) in network.points.iter().enumerate() {
                if let Some(up) = one.up {
                    self.edge(
                        SOURCE,
                        Relation::new(Layer::Physical, point(up), point(at), SOURCE),
                    );
                }
            }
            for device in network.devices.iter().filter(|one| one.present) {
                let Place::At { point: at, .. } = &device.place else {
                    continue;
                };
                let held = address(device.address.into());
                let known = format!("address:{}", device.address);
                // The machine that holds the address, when one is known to.
                let holder = self.links.iter().find(|link| {
                    link.to == known
                        && self
                            .devices
                            .get(&link.from)
                            .is_some_and(|d| d.kind == "machine")
                });
                let holder = holder.map(|link| link.from.clone());
                let name = device.name.clone().unwrap_or_else(|| held.name.clone());
                let entity = match holder {
                    Some(name) => Entity::host(name),
                    None if device.machine => Entity::host(name),
                    None => Entity::new("device", &network.prefix, name),
                };
                self.edge(
                    SOURCE,
                    Relation::new(Layer::Logical, entity.clone(), held, "IP"),
                );
                self.edge(
                    SOURCE,
                    Relation::new(Layer::Physical, point(*at), entity, SOURCE),
                );
            }
            self.sources.push(SourceOutcome {
                source: SOURCE.into(),
                part: "network".into(),
                section: Section::Ready(self.links.len() - before),
            });
        }
    }

    fn finish(self) -> Topology {
        Topology {
            devices: self.devices.into_values().collect(),
            links: self.links,
            sources: self.sources,
        }
    }
}

// Retain only a host, never user information, paths, query parameters or fragments.
fn endpoint(url: &str) -> Option<Entity> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    if let Some(v6) = authority.strip_prefix('[') {
        return Some(address(v6.split_once(']')?.0.parse().ok()?));
    }
    let host = authority.split(':').next()?.trim_end_matches('.');
    if host.is_empty() || host.contains(['\\', ' ']) {
        return None;
    }
    Some(host.parse().map_or_else(|_| hostname(host), address))
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::{model::ClusterNode, section::SourceOutcome, Section};

    #[test]
    fn equal_names_stay_scoped_and_link_filters_do_not_leave_dangling_ends() {
        let mut g = Graph::default();
        for source in ["a", "b"] {
            for scope in ["dev", "prod"] {
                let relation = Relation::new(
                    Layer::Compute,
                    Entity::host("server"),
                    Entity::new("unit", scope, "web"),
                    "runs",
                );
                g.edge(source, relation.clone());
                g.edge(source, relation);
            }
        }
        g.edge(
            "a",
            Relation::new(
                Layer::Storage,
                Entity::new("unit", "dev", "web"),
                Entity::new("volume", "", "photos"),
                "mount",
            ),
        );
        let mut map = g.finish();
        assert_eq!(map.devices.len(), 6);
        assert_eq!(map.links.len(), 5);
        map.select(Layer::Compute);
        assert_eq!(map.devices.len(), 5);
        assert_eq!(map.links.len(), 4);
        assert!(map.focus("unit:a/dev/web"));
        assert_eq!(map.links.len(), 1);
        assert_eq!(map.devices.len(), 2);
    }

    #[test]
    fn subnets_follow_the_actual_prefix_and_leases_do_not_assert_health() {
        let mut g = Graph::default();
        for (addr, prefix) in [("192.0.2.78", 26), ("2001:db8::b", 64), ("192.0.2.89", 33)] {
            g.interface(
                "node",
                &InterfaceAddress {
                    name: "eth0".into(),
                    address: addr.parse().unwrap(),
                    prefix,
                },
            );
        }
        let lease = |expires| Lease {
            address: "192.0.2.78".into(),
            host: Some("node".into()),
            hardware: Some("excluded".into()),
            expires,
        };
        g.batch(lease_batch(
            "server",
            Section::Ready(vec![lease(Some(1)), lease(None)]),
        ));
        g.batch(Batch {
            id: "other".into(),
            part: "placement",
            rows: Section::Failed("offline".into()),
        });
        let map = g.finish();
        assert_eq!(
            map.links
                .iter()
                .filter(|l| l.label.as_deref() == Some("DHCP"))
                .count(),
            1
        );
        assert_eq!(
            map.devices.iter().filter(|d| d.kind == "address").count(),
            2
        );
        assert!(map.devices.iter().any(|d| d.caption == "192.0.2.64/26"));
        assert!(map.devices.iter().any(|d| d.caption == "2001:db8::/64"));
        assert!(map.devices.iter().all(|d| d.health == Health::Unknown));
        assert_eq!(map.sources[1].section.error(), Some("offline"));
        assert!(!serde_json::to_string(&map).unwrap().contains("excluded"));
    }

    #[test]
    fn application_links_only_expose_the_host_and_converge_with_dns() {
        let mut g = Graph::default();
        g.application(&App {
            place: None,
            name: "Web".into(),
            category: "".into(),
            source: paapeos_core::model::AppSource::Declared,
            url: "https://private@WWW.example.org:443/private?private".into(),
            health: Health::Up,
            sign_in: None,
            found: Default::default(),
            checked_at: None,
        });
        g.edge(
            "resolver",
            resolve("www.example.org.", "192.0.2.1".parse().unwrap()),
        );
        let map = g.finish();
        assert_eq!(map.devices.len(), 3);
        assert_eq!(map.links[0].to, map.links[1].from);
        assert!(!serde_json::to_string(&map).unwrap().contains("private"));
    }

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
            read: None,
        };
        let mut map = Graph::base(&config, infra).finish();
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
