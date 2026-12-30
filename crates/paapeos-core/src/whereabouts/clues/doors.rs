//! The host in front of a program: what a browser opens in its place.

use super::{is_written, path_of, plain, Clues, Cluster, Led};
use crate::exposure::reach::{endpoint, is_backend, stands_for, usual_port, Route, RouteKind};
use crate::whereabouts::{only_in_a_cluster, Front, Port, Program};
use std::net::IpAddr;

/// A program of a cluster, and the port at which it is asked.
struct Asked<'a> {
    cluster: &'a Cluster,
    program: &'a Program,
    port: Option<&'a Port>,
}

impl Asked<'_> {
    /// Whether `port` of `other` is the same program.
    fn is_at(&self, other: &Program, port: Option<&Port>) -> bool {
        let own = std::ptr::eq(self.program, other);
        // Another name of the same workload may be the same program.
        let kin = own || !other.workloads.is_disjoint(&self.program.workloads);
        match (self.port, port) {
            (Some(asked), Some(port)) => {
                kin && (asked.is_one_with(port) || own && asked.number == port.number)
            }
            // One that has no ports to tell.
            (None, None) => own && other.ports.is_empty(),
            _ => false,
        }
    }
}

/// What opens an address.
impl Clues {
    /// Whether `host` is one that a proxy lets in.
    fn is_let_in(&self, host: &str) -> bool {
        let mut programs = self.clusters.values().flat_map(|one| &one.seen.programs);
        let mut routes = self.published.routes.iter();
        programs.any(|one| one.fronts.iter().any(|front| front.is_of(host)))
            || routes.any(|route| route.hosts.iter().any(|own| stands_for(own, host)))
    }

    /// The program of a cluster at `url`.
    fn asked(&self, url: &str) -> Option<Asked<'_>> {
        let (host, port) = endpoint(url)?;
        let port = port.or(usual_port(url))?;
        if let Led::To(cluster, program) = self.led(&host, Some(port), path_of(url)) {
            let port = cluster.port_at(program, &host, port);
            return Some(Asked {
                cluster,
                program,
                port,
            });
        }
        // One that answers on the network of its machine, or at its own address.
        let ip = host.parse::<IpAddr>().ok().filter(|_| self.is_sure())?;
        self.inner().find_map(|cluster| {
            let mut programs = cluster.seen.programs.iter();
            programs.find_map(|program| {
                let port = program.at_an_instance(ip, port)?;
                Some(Asked {
                    cluster,
                    program,
                    port: Some(port),
                })
            })
        })
    }

    /// The host in front of `url`, as an address to open.
    pub(super) fn front_of(&self, url: &str) -> Option<String> {
        if self.is_let_in(&endpoint(url)?.0) {
            return None;
        }
        let asked = self.asked(url);
        // A name of a cluster that sends to this very address.
        let sends = |one: &Program| {
            let mut outside = one.outside.iter();
            one.ports.len() <= 1 && !one.outside.is_empty() && outside.all(|at| is_backend(url, at))
        };
        let mut doors: Vec<(bool, bool, Front)> = Vec::new();
        for cluster in self.clusters.values() {
            for program in &cluster.seen.programs {
                for front in program.fronts.iter().filter(|front| front.opens()) {
                    let port = program.port_of(front);
                    let own = asked.as_ref().filter(|asked| {
                        std::ptr::eq(asked.cluster, cluster) && asked.is_at(program, port)
                    });
                    let is_it = own.is_some() || sends(program);
                    if is_it && self.lets_in(cluster, program, &front.host) {
                        // The very port that was asked, and the very name, first.
                        let another = own.is_some_and(|own| own.port != port);
                        let named = own.is_some_and(|own| !std::ptr::eq(own.program, program));
                        doors.push((another, named, front.clone()));
                    }
                }
            }
        }
        if doors.is_empty() {
            let routes = self.doors_of_routes(url, asked.as_ref(), &sends);
            doors.extend(routes.into_iter().map(|front| (false, false, front)));
        }
        let (_, _, mut door) = doors
            .into_iter()
            .min_by_key(|(another, named, front)| (*another, *named, order(front)))?;
        // An ingress does not always say that its proxy answers over TLS.
        let mut routes = self.published.routes.iter();
        door.tls |= routes.any(|route| {
            let own = route.hosts.iter().any(|own| is_written(own, &door.host));
            own && route.tls == Some(true)
        });
        Some(door.url())
    }

    /// The hosts whose routes lead to `url` and nowhere else.
    fn doors_of_routes(
        &self,
        url: &str,
        asked: Option<&Asked<'_>>,
        sends: &dyn Fn(&Program) -> bool,
    ) -> Vec<Front> {
        let is_it = |backend: &String| {
            let own = |asked: &Asked<'_>| {
                let mut all = asked.cluster.seen.programs.iter();
                all.any(|one| {
                    let port = asked.cluster.answers(one, backend);
                    port.is_some() && asked.is_at(one, port)
                })
            };
            is_backend(url, backend) || asked.is_some_and(own)
        };
        let whole = || {
            let all = self.published.routes.iter();
            all.filter(|route| {
                route.kind == RouteKind::Proxy && !route.partial && !route.backends.is_empty()
            })
        };
        // One host may lead to several programs, and which one is asked first
        // is not told.
        let alone = |host: &str| {
            let elsewhere = |route: &Route| {
                route.hosts.iter().any(|own| is_written(own, host))
                    && !route.backends.iter().all(is_it)
            };
            let cluster = match self.let_in(host, "/") {
                Led::Nowhere => true,
                Led::Unclear => false,
                Led::To(_, one) => {
                    let port =
                        |asked: &Asked<'_>| one.ports.iter().any(|p| asked.is_at(one, Some(p)));
                    sends(one) || asked.is_some_and(port)
                }
            };
            cluster && !whole().any(elsewhere)
        };
        let mut doors = Vec::new();
        for route in whole().filter(|route| route.backends.iter().all(is_it)) {
            for host in route.hosts.iter().map(|host| plain(host)) {
                let front = Front {
                    path: "/".into(),
                    tls: route.tls != Some(false),
                    port: None,
                    host,
                };
                if front.opens() && self.is_asked(route, &front.host) && alone(&front.host) {
                    doors.push(front);
                }
            }
        }
        doors
    }

    /// Whether no browser reaches `url`: only the cluster does.
    pub(super) fn is_inside(&self, url: &str) -> bool {
        let Some((host, _)) = endpoint(url) else {
            return false;
        };
        let Ok(ip) = host.parse::<IpAddr>() else {
            return only_in_a_cluster(url) || self.name_of(&host).is_some();
        };
        self.owner(ip).is_none()
            && self.clusters.values().any(|one| {
                let mut own = one.seen.programs.iter().flat_map(|one| &one.own);
                one.seen.instances.contains_key(&ip) || own.any(|own| *own == ip)
            })
    }
}

/// The one a person would write: over TLS, the whole host, the shortest name.
fn order(front: &Front) -> (bool, usize, usize, String) {
    let path = front.path.trim_end_matches('/').len();
    (!front.tls, path, front.host.len(), front.host.clone())
}
