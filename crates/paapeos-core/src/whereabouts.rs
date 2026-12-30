//! On which machine a program runs now, and the address a browser opens it at
//! (ADR 92).
//!
//! Nothing is guessed from a name. A cluster says which programs answer behind
//! each of its names ([`Seen`]), the reverse proxies say which host leads to
//! which address ([`Published`]), and the inventory, the pool and the clusters
//! say which machine holds an address. [`Clues`] keeps what they said and
//! follows an address from one to the next. An address that nobody tells the
//! way of is not known, and is never given to the machine of the proxy in
//! front of it.
//!
//! ```
//! use paapeos_core::whereabouts::{Clues, Front, Program, Seen};
//!
//! let mut clues = Clues::default();
//! clues.cluster("cluster", vec!["rack-1".into(), "rack-2".into()], Seen {
//!     programs: vec![Program {
//!         name: "wiki.media".into(),
//!         machines: ["rack-2".to_string()].into(),
//!         ports: vec![3000],
//!         fronts: vec![Front {
//!             host: "wiki.example.org".into(),
//!             path: "/".into(),
//!             tls: true,
//!         }],
//!         ..Program::default()
//!     }],
//!     ..Seen::default()
//! });
//! let found = clues.at(Some("http://wiki.media.svc:3000"), None);
//! assert_eq!(found.machines, ["rack-2"]);
//! assert_eq!(found.opens.as_deref(), Some("https://wiki.example.org"));
//! // No cluster that was read has this one.
//! let lost = clues.at(Some("http://notes.media.svc:3000"), None);
//! assert!(lost.machines.is_empty() && lost.opens.is_none() && lost.inside);
//! ```

use crate::config::is_http_url;
use crate::exposure::reach::{
    endpoint, is_backend, own_address, stands_for, usual_port, Published, RouteKind,
};
use crate::exposure::within::named;
use crate::service::ServiceInfo;
use crate::topology::Relation;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

/// The most addresses that are followed one after another: a host, the program
/// behind it, the address that one sends to, and one more.
const STEPS: u8 = 4;

/// What was found of one service or link.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    /// The machines it runs on now, by name; empty when that is not known.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub machines: Vec<String>,
    /// Where a browser opens it, when that is not its own address: the host in
    /// front of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opens: Option<String>,
    /// Whether its own address is one that no browser reaches, because only a
    /// cluster does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inside: bool,
    /// The machine that the configuration says it runs on, when it was found
    /// on others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared: Option<String>,
}

impl Found {
    /// Whether nothing was found that its own address does not say.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Found::default()
    }

    /// The address a browser opens, `url` being the thing's own; `None` when
    /// it has none that a browser reaches.
    ///
    /// ```
    /// use paapeos_core::whereabouts::Found;
    ///
    /// let nothing = Found::default();
    /// let own = "http://192.0.2.21:3000";
    /// assert_eq!(nothing.address(Some(own)), Some(own));
    /// assert_eq!(nothing.address(Some("http://wiki.media.svc:3000")), None);
    /// assert_eq!(nothing.address(Some("smb://192.0.2.21/films")), None);
    /// ```
    #[must_use]
    pub fn address<'a>(&'a self, url: Option<&'a str>) -> Option<&'a str> {
        let own = url.filter(|url| is_http_url(url) && !self.inside && !only_in_a_cluster(url));
        self.opens.as_deref().or(own)
    }
}

/// Whether the host of `url` is a name that means something in a cluster alone.
fn only_in_a_cluster(url: &str) -> bool {
    endpoint(url).is_some_and(|(host, _)| {
        let host = host.trim_end_matches('.');
        host.ends_with(".svc") || host.ends_with(".cluster.local")
    })
}

/// `url` as a person says it: its host, and its port when it is not the one its
/// scheme stands for.
///
/// ```
/// use paapeos_core::whereabouts::short;
///
/// assert_eq!(short("https://wiki.example.org/start").as_deref(), Some("wiki.example.org"));
/// assert_eq!(short("http://192.0.2.21:3000/").as_deref(), Some("192.0.2.21:3000"));
/// assert_eq!(short("http://[2001:db8::7]:3000").as_deref(), Some("[2001:db8::7]:3000"));
/// ```
#[must_use]
pub fn short(url: &str) -> Option<String> {
    let (host, port) = endpoint(url)?;
    let port = port.filter(|port| Some(*port) != usual_port(url));
    let six = host.contains(':');
    Some(match port {
        Some(port) if six => format!("[{host}]:{port}"),
        Some(port) => format!("{host}:{port}"),
        None => host,
    })
}

/// A host, and a path under it, that a cluster lets in to one of its programs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Front {
    /// The host, exact or with `*` for its first label.
    pub host: String,
    /// The path; `/` for all of the host.
    pub path: String,
    /// Whether it answers over TLS.
    pub tls: bool,
}

/// A name of a cluster, and what answers behind it now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Program {
    /// `<name>.<namespace>`: what its names in the cluster begin with.
    pub name: String,
    /// The workloads whose instances answer: two names of one workload are two
    /// ways to one program.
    pub workloads: BTreeSet<String>,
    /// The machines those instances are on.
    pub machines: BTreeSet<String>,
    /// The addresses of those instances, which only the cluster reaches.
    pub instances: BTreeSet<IpAddr>,
    /// The addresses the cluster gives it for what runs there.
    pub own: Vec<IpAddr>,
    /// Its addresses and names on the network.
    pub network: Vec<String>,
    /// Its ports.
    pub ports: Vec<u16>,
    /// Its ports on every machine of the cluster.
    pub node_ports: Vec<u16>,
    /// Where it sends, outside the cluster, as `host` or `host:port`.
    pub outside: Vec<String>,
    /// The hosts that lead to it.
    pub fronts: Vec<Front>,
}

impl Program {
    /// Whether `backend`, the `host:port` a proxy sends to, is this program.
    fn is_at(&self, backend: &str) -> bool {
        let Some((host, port)) = endpoint(backend) else {
            return false;
        };
        // An ingress is told with the short name of its backend too.
        let by_name = named(&host) == Some(self.name.as_str()) || host == self.name;
        let its = |ip| self.own.contains(&ip) || self.instances.contains(&ip);
        by_name || host.parse().is_ok_and(its) || self.is_on_the_network(&host, port)
    }

    /// Whether it has `host` on the network, at `port` when one is given.
    fn is_on_the_network(&self, host: &str, port: Option<u16>) -> bool {
        self.network
            .iter()
            .any(|own| own.eq_ignore_ascii_case(host))
            && port.is_none_or(|port| self.ports.contains(&port))
    }
}

/// What a cluster says of the place of its programs, at one reading.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    /// Its programs, by the names they answer to.
    pub programs: Vec<Program>,
    /// The addresses of its machines, and whose each is.
    pub nodes: BTreeMap<IpAddr, String>,
    /// The address of each instance, and the machine that one is on.
    pub instances: BTreeMap<IpAddr, String>,
    /// The addresses at which it lets hosts in: who answers there passes the
    /// request on.
    pub entrances: BTreeSet<IpAddr>,
}

/// What a cluster answers at one reading: the relations of the topology, and
/// where its programs are.
#[derive(Debug, Clone, Default)]
pub struct Sight {
    /// The relations of the topology.
    pub relations: Vec<Relation>,
    /// Where its programs are.
    pub seen: Seen,
}

struct Cluster {
    /// The machines that are the cluster.
    machines: Vec<String>,
    seen: Seen,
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
    /// The machine that the operator said holds an address.
    declared: BTreeMap<IpAddr, String>,
    /// Those that say it of themselves: an address that several hold is of none.
    held: BTreeMap<IpAddr, BTreeSet<String>>,
    /// The addresses of a name.
    names: BTreeMap<String, BTreeSet<IpAddr>>,
    clusters: BTreeMap<String, Cluster>,
    published: Published,
    /// Where a proxy that was read answers, with the port when it says one.
    entrances: BTreeSet<(IpAddr, Option<u16>)>,
}

impl Clues {
    /// A machine of the inventory, at `address` when it has one.
    pub fn declared(&mut self, name: &str, address: Option<IpAddr>) {
        self.known_as(name);
        if let Some(ip) = address.filter(dialled) {
            self.declared.entry(ip).or_insert_with(|| name.to_string());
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
        self.clusters
            .insert(id.to_string(), Cluster { machines, seen });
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

    fn known_as(&mut self, name: &str) {
        self.machines
            .entry(plain(name))
            .or_insert_with(|| name.to_string());
    }

    /// The machine that holds `ip`.
    fn owner(&self, ip: IpAddr) -> Option<String> {
        if let Some(name) = self.declared.get(&ip) {
            return Some(name.clone());
        }
        if let Some(all) = self.held.get(&ip) {
            let mut all = all.iter();
            return all.next().filter(|_| all.next().is_none()).cloned();
        }
        let mut seen = self.clusters.values().map(|one| &one.seen);
        seen.find_map(|seen| seen.nodes.get(&ip)).cloned()
    }

    /// What people call the machine that a cluster calls `node`: its own name
    /// when the inventory or the pool has it, else theirs for its address.
    fn called(&self, node: &str) -> String {
        if let Some(name) = self.machines.get(&plain(node)) {
            return name.clone();
        }
        let nodes = self.clusters.values().flat_map(|one| &one.seen.nodes);
        let mut own = nodes.filter(|(_, name)| *name == node);
        own.find_map(|(ip, _)| self.owner(*ip))
            .unwrap_or_else(|| node.to_string())
    }

    /// The machine that `word` names, when it is one: `the rack` is none.
    fn machine(&self, word: &str) -> Option<String> {
        let word = plain(word);
        if let Some(name) = self.machines.get(&word) {
            return Some(name.clone());
        }
        let all = self.clusters.values().flat_map(|one| &one.machines);
        let mut nodes = all.filter(|node| plain(node) == word);
        nodes.next().map(|node| self.called(node))
    }

    /// What a cluster has at an address.
    fn led(&self, host: &str, port: Option<u16>, path: &str) -> Led<'_> {
        let ip = host.parse::<IpAddr>().ok();
        let name = named(host);
        let mut found: Vec<(&Cluster, &Program)> = Vec::new();
        let mut hosts: Vec<(usize, &Cluster, &Program)> = Vec::new();
        let mut fronted = false;
        for cluster in self.clusters.values() {
            let node = ip.is_some_and(|ip| cluster.seen.nodes.contains_key(&ip));
            for program in &cluster.seen.programs {
                let is = match (name, ip) {
                    (Some(name), _) => program.name == name,
                    (None, Some(ip)) => {
                        program.own.contains(&ip)
                            || program.is_on_the_network(host, port)
                            || node && port.is_some_and(|port| program.node_ports.contains(&port))
                    }
                    (None, None) => program.is_on_the_network(host, port),
                };
                if is {
                    found.push((cluster, program));
                }
                if name.is_some() || ip.is_some() {
                    continue;
                }
                for front in program.fronts.iter().filter(|one| one.is_of(host)) {
                    fronted = true;
                    if under(&front.path, path) {
                        hosts.push((front.path.trim_end_matches('/').len(), cluster, program));
                    }
                }
            }
        }
        // A host leads further than the machine that takes it in, and the
        // longest path decides, as in the proxy.
        if fronted {
            let longest = hosts.iter().map(|one| one.0).max();
            found = hosts
                .into_iter()
                .filter(|one| Some(one.0) == longest)
                .map(|(_, cluster, program)| (cluster, program))
                .collect();
        }
        found.dedup_by(|a, b| std::ptr::eq(a.1, b.1));
        match found.as_slice() {
            [(cluster, program)] => Led::To(cluster, program),
            [] if name.is_none() && !fronted => Led::Nowhere,
            _ => Led::Unclear,
        }
    }

    /// Whether who answers at `ip` and `port` passes the request on.
    fn is_entrance(&self, ip: IpAddr, port: Option<u16>) -> bool {
        let usual = port.is_none_or(|port| matches!(port, 80 | 443));
        self.entrances
            .iter()
            .any(|(at, own)| *at == ip && if own.is_some() { *own == port } else { usual })
    }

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
            Led::To(_, program) => {
                let lets_in = |own: &String| {
                    let own = own.parse::<IpAddr>();
                    own.is_ok_and(|ip| self.entrances.iter().any(|(at, _)| *at == ip))
                };
                if through && program.network.iter().any(lets_in) {
                    return BTreeSet::new();
                }
                return self.machines_behind(program, steps);
            }
            Led::Unclear => return BTreeSet::new(),
            Led::Nowhere => {}
        }
        if let Some(ip) = ip {
            if through && self.is_entrance(ip, port) {
                return BTreeSet::new();
            }
            let mut seen = self.clusters.values().map(|one| &one.seen);
            let instance = seen.find_map(|seen| seen.instances.get(&ip));
            let machine = instance.map(|node| self.called(node));
            return machine.or_else(|| self.owner(ip)).into_iter().collect();
        }
        let of_host = |pattern: &String| stands_for(pattern, host);
        let routes = self.published.routes.iter();
        let mut routes = routes
            .filter(|route| route.hosts.iter().any(of_host))
            .peekable();
        if routes.peek().is_some() {
            // Which of them takes a path is not told, so they have to agree.
            let mut all = BTreeSet::new();
            for route in routes {
                let machines: BTreeSet<String> = route
                    .backends
                    .iter()
                    .filter_map(|backend| endpoint(backend))
                    .flat_map(|(host, port)| self.behind(&host, port, "", true, steps))
                    .collect();
                if !machines.is_empty() {
                    all.insert(machines);
                }
            }
            let one = all.len() == 1;
            return all.into_iter().next().filter(|_| one).unwrap_or_default();
        }
        if let Some(name) = self.machines.get(host) {
            return BTreeSet::from([name.clone()]);
        }
        let addresses = self.names.get(host).into_iter().flatten();
        addresses
            .flat_map(|ip| self.behind(&ip.to_string(), port, "", true, steps))
            .collect()
    }

    /// The machines of a program: of its instances, else of the address that it
    /// sends to.
    fn machines_behind(&self, program: &Program, steps: u8) -> BTreeSet<String> {
        if !program.machines.is_empty() {
            return program.machines.iter().map(|m| self.called(m)).collect();
        }
        let outside = program.outside.iter().filter_map(|at| endpoint(at));
        outside
            .flat_map(|(host, port)| self.behind(&host, port, "", true, steps))
            .collect()
    }

    /// Whether `host` is one that a proxy lets in.
    fn is_let_in(&self, host: &str) -> bool {
        let mut programs = self.clusters.values().flat_map(|one| &one.seen.programs);
        let mut routes = self.published.routes.iter();
        programs.any(|one| one.fronts.iter().any(|front| front.is_of(host)))
            || routes.any(|route| route.hosts.iter().any(|own| stands_for(own, host)))
    }

    /// The host in front of `url`, as an address to open.
    fn front_of(&self, url: &str) -> Option<String> {
        let (host, port) = endpoint(url)?;
        if self.is_let_in(&host) {
            return None;
        }
        let port = port.or(usual_port(url));
        let program = match self.led(&host, port, path_of(url)) {
            Led::To(cluster, program) => Some((cluster, program)),
            _ => None,
        };
        if let Some((cluster, program)) = program {
            let own = std::iter::once(program);
            // Another name of the same workload is the same program.
            let others = cluster.seen.programs.iter().filter(|other| {
                other.name != program.name && !other.workloads.is_disjoint(&program.workloads)
            });
            let door = |one: &Program| {
                one.fronts
                    .iter()
                    .filter(|one| one.opens())
                    .min_by_key(order)
                    .map(Front::url)
            };
            if let Some(door) = own.chain(others).find_map(door) {
                return Some(door);
            }
        }
        let is_it = |backend: &String| {
            is_backend(url, backend) || program.is_some_and(|(_, one)| one.is_at(backend))
        };
        let proxies = || {
            let all = self.published.routes.iter();
            all.filter(|route| route.kind == RouteKind::Proxy && !route.backends.is_empty())
        };
        let mut doors: Vec<Front> = Vec::new();
        for route in proxies().filter(|route| route.backends.iter().all(is_it)) {
            // One host may lead to several programs by the path, which a route
            // does not tell.
            let alone = |host: &&String| {
                !proxies().any(|other| {
                    let there = other.hosts.iter().any(|own| stands_for(own, host));
                    there && !other.backends.iter().all(is_it)
                })
            };
            doors.extend(route.hosts.iter().filter(alone).map(|host| Front {
                host: plain(host),
                path: "/".into(),
                tls: route.tls != Some(false),
            }));
        }
        let doors = doors.iter().filter(|door| door.opens());
        doors.min_by_key(order).map(Front::url)
    }

    /// Whether no browser reaches `url`: only the cluster does.
    fn is_inside(&self, url: &str) -> bool {
        let Some((host, _)) = endpoint(url) else {
            return false;
        };
        let ip = host.parse::<IpAddr>().ok();
        only_in_a_cluster(url)
            || ip.is_some_and(|ip| {
                let mut all = self.clusters.values().map(|one| &one.seen);
                self.owner(ip).is_none()
                    && all.any(|seen| {
                        let mut own = seen.programs.iter().flat_map(|one| &one.own);
                        seen.instances.contains_key(&ip) || own.any(|own| *own == ip)
                    })
            })
    }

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

    fn machines_of(&self, url: &str) -> Vec<String> {
        let Some((host, port)) = endpoint(url) else {
            return Vec::new();
        };
        let port = port.or(usual_port(url));
        let machines = self.behind(&host, port, path_of(url), false, STEPS);
        machines.into_iter().collect()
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
                let all: BTreeSet<String> =
                    cluster.machines.iter().map(|m| self.called(m)).collect();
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

    /// Whether two names are of one machine: they hold an address together.
    fn is_one(&self, one: &str, other: &str) -> bool {
        let holds = |name: &str, ip: &IpAddr| {
            let declared = self.declared.get(ip).is_some_and(|own| own == name);
            declared || self.held.get(ip).is_some_and(|all| all.contains(name))
        };
        let mut addresses = self.declared.keys().chain(self.held.keys());
        one == other || addresses.any(|ip| holds(one, ip) && holds(other, ip))
    }
}

/// Whether somebody else can dial `ip`.
fn dialled(ip: &IpAddr) -> bool {
    !ip.is_loopback() && !ip.is_unspecified()
}

fn plain(name: &str) -> String {
    name.trim().trim_end_matches('.').to_ascii_lowercase()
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

/// The one a person would write: over TLS, the whole host, the shortest name.
fn order(front: &&Front) -> (bool, usize, usize, String) {
    let path = front.path.trim_end_matches('/').len();
    (!front.tls, path, front.host.len(), front.host.clone())
}

impl Front {
    fn is_of(&self, host: &str) -> bool {
        stands_for(&self.host, host)
    }

    /// Whether it is one address, and no pattern of several.
    fn opens(&self) -> bool {
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_');
        !self.host.is_empty()
            && self.host.chars().all(plain)
            && self.path.chars().all(|c| plain(c) || c == '/')
    }

    fn url(&self) -> String {
        let scheme = if self.tls { "https" } else { "http" };
        let path = self.path.trim_end_matches('/');
        format!("{scheme}://{}{path}", self.host)
    }
}

#[cfg(test)]
mod tests;
