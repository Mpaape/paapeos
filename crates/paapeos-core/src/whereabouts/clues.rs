//! Following an address from what one source says to what the next one does.
//!
//! Sources may contradict each other, or be silent: a host that an ingress
//! still names may lead to another machine, and two clusters may have the same
//! names. Then nobody is believed, and the answer is that it is not known.

use super::{Found, Front, Port, Program, Seen};
use crate::config::is_http_url;
use crate::exposure::reach::{
    endpoint, own_address, stands_for, usual_port, Published, Route, RouteKind,
};
use crate::exposure::within::named;
use crate::service::ServiceInfo;
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

mod doors;

/// The most addresses that are followed one after another: a host, the program
/// behind it, the address that one sends to, and one more.
const STEPS: u8 = 4;

struct Cluster {
    /// The service that it is.
    id: String,
    /// The machines that are the cluster.
    machines: Vec<String>,
    seen: Seen,
}

impl Cluster {
    /// Whether `ip` is an address of its own: of a machine, of a program or of
    /// the proxy that lets hosts in.
    fn has(&self, ip: IpAddr) -> bool {
        let seen = &self.seen;
        let of = |one: &Program| one.own.contains(&ip) || one.is_on_the_network(&text(ip), None);
        seen.entrances.contains(&ip)
            || seen.nodes.contains_key(&ip)
            || seen.instances.contains_key(&ip)
            || seen.programs.iter().any(of)
    }

    /// Whether `backend`, where a proxy sends, is something of its own.
    fn has_backend(&self, backend: &str) -> bool {
        let Some((host, _)) = endpoint(backend) else {
            return false;
        };
        let name = named(&host).unwrap_or(&host);
        host.parse().is_ok_and(|ip| self.has(ip))
            || self.seen.programs.iter().any(|one| {
                one.name == name || one.is_on_the_network(&host, None) || one.sends_to(backend)
            })
    }

    /// The port of `program` that `host` and `port` stand for, `program` being
    /// the one that answers there.
    fn port_at<'a>(&self, program: &'a Program, host: &str, port: u16) -> Option<&'a Port> {
        let node = host
            .parse()
            .is_ok_and(|ip| self.seen.nodes.contains_key(&ip));
        let mut own = program.ports.iter();
        let everywhere = own.find(|own| node && own.node == Some(port));
        everywhere.or_else(|| program.port(port))
    }

    /// The port of `program` that `backend`, where a proxy sends, stands for;
    /// `None` when it is another program, or another port.
    fn answers<'a>(&self, program: &'a Program, backend: &str) -> Option<&'a Port> {
        let (host, port) = endpoint(backend)?;
        let port = port?;
        let ip = host.parse::<IpAddr>().ok();
        if let Some(own) = ip.and_then(|ip| program.at_an_instance(ip, port)) {
            return Some(own);
        }
        if program.sends_to(backend) {
            let ports = program.ports.as_slice();
            return ports.first().filter(|_| ports.len() == 1);
        }
        let mut ports = program.ports.iter();
        let node = ip.is_some_and(|ip| self.seen.nodes.contains_key(&ip))
            && ports.any(|own| own.node == Some(port));
        // An ingress is told with the short name of its backend too.
        let by_name = named(&host).unwrap_or(&host) == program.name;
        let its = by_name
            || node
            || ip.is_some_and(|ip| program.own.contains(&ip))
            || program.is_on_the_network(&host, Some(port));
        self.port_at(program, &host, port).filter(|_| its)
    }
}

/// Which program answers at an address of a cluster.
enum Led<'a> {
    To(&'a Cluster, &'a Program),
    /// It is a cluster's, and which program answers could not be told.
    Unclear,
    /// It is of no cluster.
    Nowhere,
}

/// All that is known of who is where.
#[derive(Default)]
pub struct Clues {
    /// The names of the machines, by the same in lowercase.
    machines: BTreeMap<String, String>,
    /// The machines that the operator said hold an address.
    declared: BTreeMap<IpAddr, BTreeSet<String>>,
    /// Those that say it of themselves.
    held: BTreeMap<IpAddr, BTreeSet<String>>,
    /// The addresses of a name, or of all those under one (`*.example.org`).
    names: BTreeMap<String, BTreeSet<IpAddr>>,
    clusters: BTreeMap<String, Cluster>,
    /// Whether a cluster that names its programs did not answer.
    silent_cluster: bool,
    published: Published,
    /// Whether a proxy did not answer.
    silent_proxy: bool,
    /// Where a proxy that was read answers, with the port when it says one.
    entrances: BTreeSet<(IpAddr, Option<u16>)>,
}

/// What is said of the machines, the clusters and the proxies.
impl Clues {
    /// A machine of the inventory, at `address` when it has one.
    pub fn declared(&mut self, name: &str, address: Option<IpAddr>) {
        self.known_as(name);
        if let Some(ip) = address.filter(dialled) {
            self.declared
                .entry(ip)
                .or_default()
                .insert(name.to_string());
        }
    }

    /// A machine that says its `addresses` itself.
    pub fn held(&mut self, name: &str, addresses: impl IntoIterator<Item = IpAddr>) {
        self.known_as(name);
        for ip in addresses.into_iter().filter(dialled) {
            self.held.entry(ip).or_default().insert(name.to_string());
        }
    }

    /// `name` resolves to `address`.
    pub fn resolves(&mut self, name: &str, address: IpAddr) {
        self.names.entry(plain(name)).or_default().insert(address);
    }

    /// The cluster of the service `id`: its `machines`, and what it said.
    pub fn cluster(&mut self, id: &str, machines: Vec<String>, seen: Seen) {
        for ip in &seen.entrances {
            self.entrances.insert((*ip, None));
        }
        let id = id.to_string();
        let cluster = Cluster {
            id: id.clone(),
            machines,
            seen,
        };
        self.clusters.insert(id, cluster);
    }

    /// A cluster that names its programs did not answer: a name that another
    /// one has may be its own.
    pub fn cluster_is_silent(&mut self) {
        self.silent_cluster = true;
    }

    /// What the reverse proxies publish.
    pub fn published(&mut self, published: Published) {
        for at in published.routes.iter().flat_map(|route| &route.addresses) {
            if let Some((host, port)) = endpoint(at) {
                if let Ok(ip) = host.parse() {
                    self.entrances.insert((ip, port));
                }
            }
        }
        self.published = published;
    }

    /// A reverse proxy did not answer: a name may lead to it, and what is
    /// behind that name is not on its machine.
    pub fn proxy_is_silent(&mut self) {
        self.silent_proxy = true;
    }

    fn known_as(&mut self, name: &str) {
        self.machines
            .entry(plain(name))
            .or_insert_with(|| name.to_string());
    }
}

/// Whose an address or a name is.
impl Clues {
    /// The machine that the operator or the machine itself said holds `ip`. An
    /// address that several hold is of none.
    fn holder(&self, ip: IpAddr) -> Option<&String> {
        let all = self.declared.get(&ip).or_else(|| self.held.get(&ip))?;
        all.first().filter(|_| all.len() == 1)
    }

    /// The machine at `ip`, by what a cluster says too.
    fn owner(&self, ip: IpAddr) -> Option<String> {
        if self.declared.contains_key(&ip) || self.held.contains_key(&ip) {
            return self.holder(ip).cloned();
        }
        let own = |one: &Cluster| Some(self.called(one, one.seen.nodes.get(&ip)?));
        let all: BTreeSet<String> = self.clusters.values().filter_map(own).collect();
        all.first().filter(|_| all.len() == 1).cloned()
    }

    /// What people call the machine that `cluster` calls `node`: its own name
    /// when the inventory or the pool has it, else theirs for its address. A
    /// machine of that name at other addresses is another one.
    fn called(&self, cluster: &Cluster, node: &str) -> String {
        let nodes = cluster.seen.nodes.iter();
        let mut own = nodes.filter(|(_, name)| *name == node);
        let there = own.find_map(|(ip, _)| self.holder(*ip));
        let named = self.machines.get(&plain(node));
        let called = match (named, there) {
            (Some(named), Some(there)) if !self.is_one(named, there) => Some(there),
            _ => named.or(there),
        };
        called.map_or_else(|| node.to_string(), String::clone)
    }

    /// The machine that `word` names, when it is one: `the rack` is none.
    fn machine(&self, word: &str) -> Option<String> {
        let word = plain(word);
        if let Some(name) = self.machines.get(&word) {
            return Some(name.clone());
        }
        self.clusters.values().find_map(|cluster| {
            let mut nodes = cluster.machines.iter();
            let node = nodes.find(|node| plain(node) == word)?;
            Some(self.called(cluster, node))
        })
    }

    /// Whether `word` is the name of a machine that is known.
    #[must_use]
    pub fn is_machine(&self, word: &str) -> bool {
        self.machine(word).is_some()
    }

    /// Whether two names are of one machine: they hold an address together.
    fn is_one(&self, one: &str, other: &str) -> bool {
        let mut all = self.declared.iter().chain(&self.held).map(|(ip, _)| ip);
        let holds = |name: &str, ip: &IpAddr| {
            let mut said = [&self.declared, &self.held].into_iter();
            said.any(|said| said.get(ip).is_some_and(|all| all.contains(name)))
        };
        one == other || all.any(|ip| holds(one, ip) && holds(other, ip))
    }

    /// The addresses that `host` resolves to, by its own name or by the one
    /// that stands for all those under another.
    fn addresses_of(&self, host: &str) -> Option<&BTreeSet<IpAddr>> {
        let own = self.names.get(host);
        own.or_else(|| {
            let mut under = host.split_once('.').map(|(_, rest)| rest);
            while let Some(rest) = under {
                if let Some(all) = self.names.get(&format!("*.{rest}")) {
                    return Some(all);
                }
                under = rest.split_once('.').map(|(_, rest)| rest);
            }
            None
        })
    }

    /// Whether who answers for `host` at `ip` may answer for others too, and
    /// then pass each on: with a proxy that did not answer, with another name
    /// there, and with a name that stands for many. The machine's own name is
    /// of the machine.
    fn is_shared(&self, host: &str, ip: IpAddr, port: Option<u16>) -> bool {
        if !is_usual(port) {
            return false;
        }
        let machine = self.owner(ip).map(|name| plain(&name));
        let is_its = |name: &str| {
            let first = name.split('.').next();
            machine.as_deref().is_some_and(|own| {
                own == name || first == Some(own) || own.split('.').next() == first
            })
        };
        let mut others = self
            .names
            .iter()
            .filter(|(name, all)| *name != host && all.contains(&ip));
        !is_its(host)
            && (self.silent_proxy
                || !self.names.contains_key(host)
                || others.any(|(name, _)| !is_its(name)))
    }
}

/// Who answers for an address.
impl Clues {
    /// The clusters whose own names and addresses this server's
    /// configuration can mean: the one it runs in, when that is known.
    fn inner(&self) -> impl Iterator<Item = &Cluster> {
        let ours = self.clusters.values().any(|one| one.seen.ours);
        let all = self.clusters.values();
        all.filter(move |one| !ours || one.seen.ours)
    }

    /// Whether no silent cluster may have the same names and addresses.
    fn is_sure(&self) -> bool {
        !self.silent_cluster || self.clusters.values().any(|one| one.seen.ours)
    }

    /// The `<name>.<namespace>` that `host` is in a cluster. Without `.svc` it
    /// is one only when a cluster has it and nobody else resolves it.
    fn name_of<'a>(&self, host: &'a str) -> Option<&'a str> {
        named(host).or_else(|| {
            let mut all = self.inner().flat_map(|one| &one.seen.programs);
            let own = all.any(|one| one.name == host);
            (own && self.addresses_of(host).is_none()).then_some(host)
        })
    }

    /// What a cluster has at an address.
    fn led(&self, host: &str, port: Option<u16>, path: &str) -> Led<'_> {
        let ip = host.parse::<IpAddr>().ok();
        let name = self.name_of(host).filter(|_| ip.is_none());
        let mut found: Vec<(&Cluster, &Program)> = Vec::new();
        for cluster in self.inner() {
            let own = |one: &&Program| match name {
                Some(name) => one.name == name,
                None => ip.is_some_and(|ip| one.own.contains(&ip)),
            };
            let programs = cluster.seen.programs.iter().filter(own);
            found.extend(programs.map(|one| (cluster, one)));
        }
        if name.is_some() || !found.is_empty() {
            return match found.as_slice() {
                [(cluster, program)] if self.is_sure() => Led::To(cluster, program),
                _ => Led::Unclear,
            };
        }
        // A host leads further than the machine that takes it in.
        if ip.is_none() {
            match self.let_in(host, path) {
                Led::Nowhere => {}
                led => return led,
            }
        }
        for cluster in self.clusters.values() {
            let node = ip.is_some_and(|ip| cluster.seen.nodes.contains_key(&ip));
            let there = |one: &&Program| {
                let mut ports = one.ports.iter();
                one.is_on_the_network(host, port)
                    || node && port.is_some() && ports.any(|own| own.node == port)
            };
            let programs = cluster.seen.programs.iter().filter(there);
            found.extend(programs.map(|one| (cluster, one)));
        }
        match found.as_slice() {
            [] => Led::Nowhere,
            [(cluster, program)] => Led::To(cluster, program),
            _ => Led::Unclear,
        }
    }

    /// The program that an ingress leads `path` of `host` to. As in the proxy,
    /// a host that is written comes before a pattern, and then the longest
    /// path does.
    fn let_in(&self, host: &str, path: &str) -> Led<'_> {
        let mut all: Vec<(bool, &Front, &Cluster, &Program)> = Vec::new();
        for cluster in self.clusters.values() {
            for program in &cluster.seen.programs {
                let fronts = program.fronts.iter().filter(|front| front.is_of(host));
                all.extend(
                    fronts.map(|front| (is_written(&front.host, host), front, cluster, program)),
                );
            }
        }
        let written = all.iter().any(|one| one.0);
        all.retain(|one| one.0 == written && self.lets_in(one.2, one.3, host));
        let other = |route: &Route| {
            let own = route.hosts.iter().any(|own| is_written(own, host));
            own && route.kind == RouteKind::Proxy && !route.backends.is_empty()
        };
        if all.is_empty() || !written && self.published.routes.iter().any(other) {
            return Led::Nowhere;
        }
        let length = |front: &Front| front.path.trim_end_matches('/').len();
        all.retain(|one| under(&one.1.path, path));
        let longest = all.iter().map(|one| length(one.1)).max();
        all.retain(|one| Some(length(one.1)) == longest);
        all.dedup_by(|a, b| std::ptr::eq(a.3, b.3));
        match all.as_slice() {
            [(_, _, cluster, program)] => Led::To(cluster, program),
            _ => Led::Unclear,
        }
    }

    /// Whether `host`, which an ingress of `cluster` names for `program`, does
    /// come in there. An ingress that stayed behind names a host that leads
    /// elsewhere now.
    fn lets_in(&self, cluster: &Cluster, program: &Program, host: &str) -> bool {
        let of_host = |route: &&Route| {
            let exact = route.hosts.iter().any(|own| is_written(own, host));
            exact && route.kind == RouteKind::Proxy && !route.backends.is_empty()
        };
        let routes: Vec<&Route> = self.published.routes.iter().filter(of_host).collect();
        let (own, others): (Vec<&Route>, Vec<&Route>) = routes
            .into_iter()
            .partition(|route| route.backends.iter().any(|at| cluster.has_backend(at)));
        let mut rivals = others.into_iter().filter(|route| {
            let mut backends = route.backends.iter();
            // Where that program sends is not told: it may be there.
            !program.untold && !route.partial && backends.any(|at| self.is_of_a_machine(at))
        });
        let Some(addresses) = self.addresses_of(host) else {
            return rivals.next().is_none();
        };
        let answers = |route: &Route| addresses.iter().any(|ip| self.answers_at(route, *ip));
        if addresses.iter().any(|ip| cluster.has(*ip)) {
            return !rivals.any(answers);
        }
        if addresses.iter().all(|ip| self.holder(*ip).is_some()) {
            // Another proxy takes it in: only one that hands it on here counts,
            // and not what the ingress says of itself.
            let mut own = own.into_iter().filter(|route| route.source != cluster.id);
            return own.any(|route| route.addresses.is_empty() || answers(route));
        }
        rivals.next().is_none()
    }

    /// Whether `backend` is at a machine that is known.
    fn is_of_a_machine(&self, backend: &str) -> bool {
        let Some((host, _)) = endpoint(backend) else {
            return false;
        };
        let held = |ip: IpAddr| self.holder(ip).is_some();
        match host.parse::<IpAddr>() {
            Ok(ip) => held(ip),
            Err(_) => {
                let mut addresses = self.addresses_of(&host).into_iter().flatten();
                self.machines.contains_key(&host) || addresses.any(|ip| held(*ip))
            }
        }
    }

    /// Whether the proxy of `route` answers at `ip`, or on the machine of it.
    fn answers_at(&self, route: &Route, ip: IpAddr) -> bool {
        let own = route.addresses.iter().filter_map(|at| endpoint(at));
        let mut own = own.filter_map(|(host, _)| host.parse::<IpAddr>().ok());
        let machine = self.owner(ip);
        own.any(|at| at == ip || machine.is_some() && self.owner(at) == machine)
    }

    /// Whether `host` may come in at the proxy of `route`: not when it leads to
    /// another machine that is known.
    fn is_asked(&self, route: &Route, host: &str) -> bool {
        let Some(addresses) = self.addresses_of(host) else {
            return true;
        };
        let elsewhere = |ip: &IpAddr| {
            let known = self.holder(*ip).is_some() || self.entrances.iter().any(|(at, _)| at == ip);
            known && !self.answers_at(route, *ip)
        };
        route.addresses.is_empty() || !addresses.iter().all(elsewhere)
    }

    /// The routes that lead `path` of `host` on, as far as a proxy tells.
    fn routes_of(&self, host: &str, path: &str) -> Vec<&Route> {
        let of_host = |route: &&Route| {
            let mut hosts = route.hosts.iter();
            hosts.any(|own| stands_for(own, host)) && self.is_asked(route, host)
        };
        let mut all: Vec<&Route> = self.published.routes.iter().filter(of_host).collect();
        let written = |route: &&Route| route.hosts.iter().any(|own| is_written(own, host));
        if all.iter().any(written) {
            all.retain(written);
        }
        // One that takes some paths alone does not take the first page.
        if path == "/" && all.iter().any(|route| !route.partial) {
            all.retain(|route| !route.partial);
        }
        all
    }

    /// Whether who answers at `ip` and `port` passes the request on.
    fn is_entrance(&self, ip: IpAddr, port: Option<u16>) -> bool {
        self.entrances.iter().any(|(at, own)| {
            let there = if own.is_some() {
                *own == port
            } else {
                is_usual(port)
            };
            *at == ip && there
        })
    }

    /// Whether `program` is the proxy that lets hosts in.
    fn passes_on(&self, program: &Program) -> bool {
        let entrance = |own: &String| {
            let own = own.parse::<IpAddr>();
            own.is_ok_and(|ip| self.entrances.iter().any(|(at, _)| *at == ip))
        };
        let mut ports = program.ports.iter();
        ports.any(|port| is_usual(Some(port.number))) && program.network.iter().any(entrance)
    }

    /// Whether `backend` is another proxy, whose own routes say more.
    fn hands_on(&self, backend: &str) -> bool {
        endpoint(backend).is_some_and(|(host, port)| {
            let entrance = host.parse().is_ok_and(|ip| self.is_entrance(ip, port));
            entrance
                || matches!(self.led(&host, port, ""), Led::To(_, program) if self.passes_on(program))
        })
    }
}

/// The machines behind an address.
impl Clues {
    /// The machines behind an address. `through` says that a name or a proxy
    /// led there: then a proxy that answers is not the program.
    fn behind(
        &self,
        host: &str,
        port: Option<u16>,
        path: &str,
        through: bool,
        steps: u8,
    ) -> BTreeSet<String> {
        let host = host.trim_end_matches('.');
        let ip = host.parse::<IpAddr>().ok();
        let nobody = ip.is_some_and(|ip| !dialled(&ip)) || host == "localhost";
        let Some(steps) = steps.checked_sub(1).filter(|_| !nobody) else {
            return BTreeSet::new();
        };
        match self.led(host, port, path) {
            Led::To(cluster, program) => {
                if through && self.passes_on(program) {
                    return BTreeSet::new();
                }
                return match instance_in(host, program) {
                    Some(one) => {
                        let node = program.each.get(one).into_iter();
                        node.map(|node| self.called(cluster, node)).collect()
                    }
                    None => self.machines_behind(cluster, program, steps),
                };
            }
            Led::Unclear => return BTreeSet::new(),
            Led::Nowhere => {}
        }
        if let Some(ip) = ip {
            if through && self.is_entrance(ip, port) {
                return BTreeSet::new();
            }
            let on = |one: &Cluster| Some(self.called(one, one.seen.instances.get(&ip)?));
            let on: BTreeSet<String> = self.inner().filter_map(on).collect();
            if on.len() == 1 && self.is_sure() {
                return on;
            }
            return self.owner(ip).into_iter().collect();
        }
        let routes = self.routes_of(host, path);
        if !routes.is_empty() {
            return self.machines_of_routes(&routes, steps);
        }
        let named = self.machines.get(host);
        if let Some(addresses) = self.addresses_of(host) {
            let own = addresses
                .iter()
                .filter(|ip| !self.is_shared(host, **ip, port));
            let found: BTreeSet<String> = own
                .flat_map(|ip| self.behind(&text(*ip), port, "", true, steps))
                .collect();
            // A machine may be called as a name that leads to another one.
            let mut holders = addresses.iter().filter_map(|ip| self.holder(*ip));
            if !found.is_empty() || holders.any(|one| Some(one) != named) {
                return found;
            }
        }
        named.into_iter().cloned().collect()
    }

    /// The machines that `routes` of one host lead to. Which of them takes a
    /// path is not told, so they have to agree.
    fn machines_of_routes(&self, routes: &[&Route], steps: u8) -> BTreeSet<String> {
        let mut all = BTreeSet::new();
        for route in routes.iter().filter(|route| !route.backends.is_empty()) {
            let backends = route
                .backends
                .iter()
                .filter_map(|backend| endpoint(backend));
            let machines: BTreeSet<String> = backends
                .flat_map(|(host, port)| self.behind(&host, port, "", true, steps))
                .collect();
            // What only hands it to another proxy says nothing of the program.
            if !machines.is_empty() || !route.backends.iter().all(|at| self.hands_on(at)) {
                all.insert(machines);
            }
        }
        let one = all.len() == 1;
        all.pop_first().filter(|_| one).unwrap_or_default()
    }

    /// The machines of a program: of its instances, else of the address that it
    /// sends to, else of the one that a proxy says it sends its host to.
    fn machines_behind(&self, cluster: &Cluster, program: &Program, steps: u8) -> BTreeSet<String> {
        if !program.machines.is_empty() {
            let own = program.machines.iter();
            return own.map(|node| self.called(cluster, node)).collect();
        }
        if program.untold {
            let fronts = program.fronts.iter();
            let mut whole = fronts.filter(|front| {
                front.opens() && front.path == "/" && self.lets_in(cluster, program, &front.host)
            });
            return whole.next().map_or_else(BTreeSet::new, |front| {
                let mut routes = self.routes_of(&front.host, "/");
                routes.retain(|route| route.source != cluster.id);
                self.machines_of_routes(&routes, steps)
            });
        }
        let outside = program.outside.iter().filter_map(|at| endpoint(at));
        outside
            .flat_map(|(host, port)| self.behind(&host, port, "", true, steps))
            .collect()
    }

    fn machines_of(&self, url: &str) -> Vec<String> {
        let Some((host, port)) = endpoint(url) else {
            return Vec::new();
        };
        let port = port.or(usual_port(url));
        let machines = self.behind(&host, port, path_of(url), false, STEPS);
        machines.into_iter().collect()
    }
}

impl Clues {
    /// What is known of the program at `url`. `door` is the host that the
    /// configuration names in front of it.
    #[must_use]
    pub fn at(&self, url: Option<&str>, door: Option<&str>) -> Found {
        let machines = url.map(|url| self.machines_of(url)).unwrap_or_default();
        let web = url.filter(|url| is_http_url(url));
        let named = door.and_then(|host| match web {
            // Its own address is the page of that host already.
            Some(url) if own_address(host, url).is_none() => url
                .strip_prefix("http://")
                .map(|rest| format!("https://{host}{}", page(rest))),
            _ => Some(format!("https://{host}")),
        });
        let opens = named.or_else(|| {
            web.filter(|_| door.is_none())
                .and_then(|url| self.front_of(url))
        });
        Found {
            machines,
            inside: web.is_some_and(|url| self.is_inside(url)),
            opens,
            declared: None,
        }
    }

    /// What is known of `service`, with `door` as in [`Clues::at`]. What its
    /// configuration says in `runs_on` stays a word, and is only compared: a
    /// machine that is not the one it was found on is in [`Found::declared`].
    #[must_use]
    pub fn service(&self, service: &ServiceInfo, door: Option<&str>) -> Found {
        let mut found = self.at(service.url.as_deref(), door);
        if found.machines.is_empty() && service.url.is_none() {
            let asked = service.health_url.as_deref();
            found.machines = asked.map(|url| self.machines_of(url)).unwrap_or_default();
        }
        // A cluster is its machines, whichever of them its address names.
        if let Some(cluster) = self.clusters.get(&service.id) {
            if cluster.machines.len() > 1 || found.machines.is_empty() {
                let all = cluster.machines.iter();
                let all: BTreeSet<String> = all.map(|m| self.called(cluster, m)).collect();
                found.machines = all.into_iter().collect();
            }
        }
        let said = service
            .runs_on
            .as_deref()
            .and_then(|word| self.machine(word));
        let elsewhere = |said: &String| !found.machines.iter().any(|one| self.is_one(one, said));
        found.declared = said.filter(|said| !found.machines.is_empty() && elsewhere(said));
        found
    }
}

/// Whether somebody else can dial `ip`.
fn dialled(ip: &IpAddr) -> bool {
    !ip.is_loopback() && !ip.is_unspecified()
}

/// Whether `port` is one that a browser asks without being told, where a proxy
/// tells programs apart by their hosts.
fn is_usual(port: Option<u16>) -> bool {
    port.is_none_or(|port| matches!(port, 80 | 443))
}

fn text(ip: IpAddr) -> String {
    ip.to_string()
}

fn plain(name: &str) -> String {
    name.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// Whether `own` is `host` itself, and no pattern of several.
fn is_written(own: &str, host: &str) -> bool {
    own.trim_end_matches('.').eq_ignore_ascii_case(host)
}

/// The instance that `host` names under the name of `program`: `wiki-0` of
/// `wiki-0.wiki.media.svc`.
fn instance_in<'a>(host: &'a str, program: &Program) -> Option<&'a str> {
    let host = host.strip_suffix(".cluster.local").unwrap_or(host);
    let before = host.strip_suffix(".svc")?.strip_suffix(&program.name)?;
    before.strip_suffix('.')
}

/// What follows the host in `rest`, an address without its scheme.
fn page(rest: &str) -> &str {
    rest.find(['/', '?', '#']).map_or("", |at| &rest[at..])
}

/// The path of `url`, `/` when it has none.
fn path_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = page(rest).split(['?', '#']).next();
    path.filter(|path| !path.is_empty()).unwrap_or("/")
}

/// Whether `path` is `front`, or below it.
fn under(front: &str, path: &str) -> bool {
    let front = front.trim_end_matches('/');
    let rest = path.strip_prefix(front);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}
