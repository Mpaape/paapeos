//! Whether an address is one that only a cluster reaches (ADR 85).
//!
//! A cluster gives its services addresses and names that mean something to
//! what runs in it alone. That says nothing by itself of the network: the same
//! service may also have an address there, or send what it receives to a
//! machine of the network. So an address is [`Within::Inside`] only when the
//! cluster itself said that nothing else leads to it, and [`Within::NotKnown`]
//! when nobody could tell.

use super::reach::{endpoint, usual_port, Published};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::IpAddr;

/// A service of a cluster, as the cluster says it is reached.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterService {
    /// `<name>.<namespace>`: what its names in the cluster begin with.
    pub name: String,
    /// The addresses that the cluster gives it for what runs there.
    #[serde(default)]
    pub addresses: Vec<IpAddr>,
    /// Its ports, each with whether the network also reaches what answers
    /// there: by an address of the network that the cluster gives it, or that
    /// it gives another service of the same programs. `None` when it cannot be
    /// told, as of a service that sends to an address outside the cluster.
    #[serde(default)]
    pub ports: BTreeMap<u16, Option<bool>>,
    /// Whether this server runs in that cluster too. One that does not, and is
    /// answered there all the same, shows that the cluster is not alone.
    #[serde(default)]
    pub ours: bool,
}

/// From where an address is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Within {
    /// It is no address of a cluster's own.
    NotACluster,
    /// It is, and the network reaches the same program all the same.
    Network,
    /// Only what runs in the cluster reaches it.
    Inside,
    /// It is, and whether the network reaches it could not be told.
    NotKnown,
}

/// The `<name>.<namespace>` that `host` names in a cluster, whichever way it
/// is written: `wiki.media.svc`, `wiki.media.svc.cluster.local`, or one
/// program of it (`wiki-0.wiki.media.svc`). `media.svc` names nothing there.
pub(crate) fn named(host: &str) -> Option<&str> {
    let host = host.trim_end_matches('.');
    let host = host.strip_suffix(".cluster.local").unwrap_or(host);
    let host = host.strip_suffix(".svc")?;
    let (before, _) = host.rsplit_once('.')?;
    let begins = before.rfind('.').map_or(0, |dot| dot + 1);
    (!before.is_empty() && !before.ends_with('.')).then(|| &host[begins..])
}

impl Published {
    /// From where the address `url` is reached, by what the clusters said of
    /// themselves; `answered` says whether it answered this server.
    ///
    /// ```
    /// use paapeos_core::exposure::reach::Published;
    /// use paapeos_core::exposure::within::{ClusterService, Within};
    ///
    /// let published = Published {
    ///     cluster: vec![ClusterService {
    ///         name: "wiki.media".into(),
    ///         addresses: vec!["198.51.100.7".parse().unwrap()],
    ///         ports: [(3000, Some(false)), (443, Some(true))].into(),
    ///         ours: true,
    ///     }],
    ///     ..Published::default()
    /// };
    /// let within = |url| published.within(url, true);
    /// assert_eq!(within("http://wiki.media.svc:3000/start"), Within::Inside);
    /// assert_eq!(within("http://198.51.100.7:3000"), Within::Inside);
    /// // The same program has an address on the network at this port.
    /// assert_eq!(within("https://wiki.media.svc.cluster.local"), Within::Network);
    /// // No cluster that was read has this one.
    /// assert_eq!(within("http://notes.media.svc:3000"), Within::NotKnown);
    /// assert_eq!(within("http://192.0.2.21:3000"), Within::NotACluster);
    /// ```
    #[must_use]
    pub fn within(&self, url: &str, answered: bool) -> Within {
        let Some((host, port)) = endpoint(url) else {
            return Within::NotACluster;
        };
        let address = host.parse::<IpAddr>().ok();
        let name = named(&host).filter(|_| address.is_none());
        let mut own = self
            .cluster
            .iter()
            .filter(|one| match address {
                Some(address) => one.addresses.contains(&address),
                None => name == Some(one.name.as_str()),
            })
            .peekable();
        if own.peek().is_none() {
            return if name.is_some() {
                Within::NotKnown
            } else {
                Within::NotACluster
            };
        }
        // What is an address of one cluster may be one of the network too: a
        // proxy, or a service of another cluster, answers there.
        if address.is_some_and(|address| self.on_the_network(address)) {
            return Within::Network;
        }
        let port = port.or(usual_port(url));
        let mut within = Within::Inside;
        for one in own {
            match port.and_then(|port| *one.ports.get(&port)?) {
                Some(true) => return Within::Network,
                Some(false) if one.ours || !answered => {}
                _ => within = Within::NotKnown,
            }
        }
        within
    }

    /// Whether a route or a listener answers at `address`.
    fn on_the_network(&self, address: IpAddr) -> bool {
        let routes = self.routes.iter().flat_map(|route| &route.addresses);
        let listeners = self.listeners.iter().flat_map(|one| &one.addresses);
        routes
            .chain(listeners)
            .filter_map(|at| endpoint(at)?.0.parse::<IpAddr>().ok())
            .any(|at| at == address)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exposure::reach::Listener;

    fn service(name: &str, address: &str, port: Option<bool>, ours: bool) -> ClusterService {
        ClusterService {
            name: name.into(),
            addresses: vec![address.parse().unwrap()],
            ports: [(3000, port)].into(),
            ours,
        }
    }

    fn cluster(cluster: Vec<ClusterService>) -> Published {
        Published {
            cluster,
            ..Published::default()
        }
    }

    #[test]
    fn a_name_of_a_cluster_is_read_whichever_way_it_is_written() {
        for (host, name) in [
            ("wiki.media.svc", Some("wiki.media")),
            ("wiki.media.svc.", Some("wiki.media")),
            ("wiki.media.svc.cluster.local", Some("wiki.media")),
            ("wiki-0.wiki.media.svc.cluster.local", Some("wiki.media")),
            // A name of somebody's own network, and names that are none.
            ("media.svc", None),
            ("svc", None),
            (".media.svc", None),
            ("..svc", None),
            ("wiki.media.svc.example.org", None),
            ("wiki.svc.cluster.local.example.org", None),
            ("svc.example.org", None),
        ] {
            assert_eq!(named(host), name, "{host}");
        }
    }

    /// Two clusters are often given the same addresses, and a service of one
    /// may have an address that is internal in the other.
    #[test]
    fn an_address_inside_one_cluster_may_be_on_the_network() {
        let url = "http://198.51.100.7:3000";
        let mut published = cluster(vec![service(
            "wiki.media",
            "198.51.100.7",
            Some(false),
            true,
        )]);
        assert_eq!(published.within(url, true), Within::Inside);
        // The load balancer of another cluster answers there.
        published.listeners.push(Listener {
            source: "other".into(),
            name: "web/shop".into(),
            service: None,
            addresses: vec!["198.51.100.7".into()],
            ports: vec!["3000/TCP".into()],
        });
        assert_eq!(published.within(url, true), Within::Network);
        // So does one of the same name, of a second cluster.
        let two = |other| {
            let own = service("wiki.media", "198.51.100.7", Some(false), true);
            let other = service("wiki.media", "203.0.113.9", other, false);
            cluster(vec![own, other]).within("http://wiki.media.svc:3000", true)
        };
        assert_eq!(two(Some(true)), Within::Network);
        assert_eq!(two(None), Within::NotKnown);
    }

    #[test]
    fn what_no_cluster_tells_is_not_known_and_never_inside() {
        let name = "http://wiki.media.svc:3000";
        assert_eq!(Published::default().within(name, true), Within::NotKnown);
        assert_eq!(Published::default().within(name, false), Within::NotKnown);
        let of = |port, ours| cluster(vec![service("wiki.media", "198.51.100.7", port, ours)]);
        // It may send to a machine of the network, or the port is not its own.
        assert_eq!(of(None, true).within(name, true), Within::NotKnown);
        let other = "http://wiki.media.svc:3001";
        assert_eq!(of(Some(false), true).within(other, true), Within::NotKnown);
        // This server is not in that cluster, and was answered there.
        for url in [name, "http://198.51.100.7:3000"] {
            let published = of(Some(false), false);
            assert_eq!(published.within(url, true), Within::NotKnown);
            assert_eq!(published.within(url, false), Within::Inside);
        }
    }
}
