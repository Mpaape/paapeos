//! On which machine a program runs now, and the address a browser opens it at
//! (ADR 92).
//!
//! Nothing is guessed from a name. A cluster says which programs answer behind
//! each of its names ([`Seen`]), the reverse proxies say which host leads to
//! which address ([`Published`](crate::exposure::reach::Published)), and the inventory, the pool and the clusters
//! say which machine holds an address. [`Clues`] keeps what they said and
//! follows an address from one to the next. An address that nobody tells the
//! way of is not known, and is never given to the machine of the proxy in
//! front of it.
//!
//! ```
//! use paapeos_core::whereabouts::{Clues, Front, Port, Program, Seen};
//!
//! let mut clues = Clues::default();
//! clues.cluster("cluster", vec!["rack-1".into(), "rack-2".into()], Seen {
//!     programs: vec![Program {
//!         name: "wiki.media".into(),
//!         machines: ["rack-2".to_string()].into(),
//!         ports: vec![Port::new(3000)],
//!         fronts: vec![Front {
//!             host: "wiki.example.org".into(),
//!             path: "/".into(),
//!             tls: true,
//!             port: Some(3000),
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
use crate::exposure::reach::{endpoint, stands_for, usual_port};
use crate::topology::Relation;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

mod clues;
pub use clues::Clues;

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
    /// The port of the program that it leads to, when it is told.
    pub port: Option<u16>,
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

/// A port of a program, and who answers there: the instances behind one name
/// may hold several programs, each at a port of its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Port {
    /// The port itself.
    pub number: u16,
    /// The one it has on every machine of the cluster.
    pub node: Option<u16>,
    /// The one of the instances that it leads to, when it is told.
    pub to: Option<u16>,
    /// Which program of the instances answers there, when it is told.
    pub answers: Option<String>,
}

impl Port {
    /// A port that is the same at the instances.
    #[must_use]
    pub fn new(number: u16) -> Port {
        Port {
            number,
            to: Some(number),
            ..Port::default()
        }
    }

    /// Whether the same program answers at both, the instances being the same.
    fn is_one_with(&self, other: &Port) -> bool {
        self.to.is_some() && self.to == other.to
            || self.answers.is_some() && self.answers == other.answers
    }
}

/// A name of a cluster, and what answers behind it now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Program {
    /// `<name>.<namespace>`: what its names in the cluster begin with.
    pub name: String,
    /// The workloads whose instances answer: two names of one workload may be
    /// two ways to one program.
    pub workloads: BTreeSet<String>,
    /// The machines those instances are on.
    pub machines: BTreeSet<String>,
    /// The addresses of those instances: the cluster's own, or the machine's
    /// when the program answers on its network.
    pub instances: BTreeSet<IpAddr>,
    /// The machine of each instance, by the name that comes before the
    /// program's: `wiki-0` of `wiki-0.wiki.media.svc`.
    pub each: BTreeMap<String, String>,
    /// The addresses the cluster gives it for what runs there.
    pub own: Vec<IpAddr>,
    /// Its addresses and names on the network.
    pub network: Vec<String>,
    /// Its ports.
    pub ports: Vec<Port>,
    /// Where it sends, outside the cluster, as `host` or `host:port`.
    pub outside: Vec<String>,
    /// Whether it sends somewhere that could not be read.
    pub untold: bool,
    /// The hosts that lead to it.
    pub fronts: Vec<Front>,
}

impl Program {
    /// Its port `number`. A name that stands for the instances themselves is
    /// asked at a port of theirs.
    fn port(&self, number: u16) -> Option<&Port> {
        let own = self.ports.iter().find(|port| port.number == number);
        own.or_else(|| self.ports.iter().find(|port| port.to == Some(number)))
    }

    /// The port that `front` leads to.
    fn port_of(&self, front: &Front) -> Option<&Port> {
        match (front.port, self.ports.as_slice()) {
            (Some(number), _) => self.port(number),
            (None, [one]) => Some(one),
            (None, _) => None,
        }
    }

    /// Whether it has `host` on the network, at `port` when one is given.
    fn is_on_the_network(&self, host: &str, port: Option<u16>) -> bool {
        self.network
            .iter()
            .any(|own| own.eq_ignore_ascii_case(host))
            && port.is_none_or(|port| self.ports.iter().any(|own| own.number == port))
    }

    /// Whether it sends to `backend`, outside the cluster.
    fn sends_to(&self, backend: &str) -> bool {
        let at = endpoint(backend);
        at.is_some() && self.outside.iter().any(|own| endpoint(own) == at)
    }

    /// The port at which an instance at `ip` answers as `port`.
    fn at_an_instance(&self, ip: IpAddr, port: u16) -> Option<&Port> {
        let mut own = self.ports.iter();
        own.find(|own| own.to == Some(port) && self.instances.contains(&ip))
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
    /// Whether this server runs in it: then a name of a cluster is its own.
    pub ours: bool,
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

#[cfg(test)]
mod tests;
