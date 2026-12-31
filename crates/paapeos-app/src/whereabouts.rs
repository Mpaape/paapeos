//! The machine each service and each link runs on now, and the address that
//! opens it (ADR 92): what the inventory, the pool, the clusters, the reverse
//! proxies and the name servers say, followed by [`Clues`].
//!
//! It is read of the whole server, from what the topology and the screens of
//! the network read already, and each caller is told only of what they may
//! open. Without an answer of a source, what it alone knows is not known.

use crate::screens::network::map::inner;
use crate::{Cached, Service, SLOW_TTL};
use paapeos_core::access::{link_slug, Level, Resource};
use paapeos_core::config::HostEntry;
use paapeos_core::model::{App, AppSource, DnsOutcome};
use paapeos_core::service::{Capability, ServiceStatus};
use paapeos_core::topology::Layer;
use paapeos_core::whereabouts::{Clues, Found};
use paapeos_core::Section;
use std::collections::BTreeSet;
use std::net::IpAddr;
use std::sync::Arc;

impl Service {
    /// `[[inventory]]`: the machines, by the names people gave them.
    #[must_use]
    pub fn with_inventory(mut self, inventory: Vec<HostEntry>) -> Service {
        self.inventory = inventory;
        self.caches.whereabouts = Cached::new(crate::DATA_TTL);
        self
    }

    /// Who is where, as the whole server knows it, read again after a few
    /// seconds: a program that moved is found where it is.
    pub async fn whereabouts(&self) -> Arc<Clues> {
        let whole = self.whole();
        let cache = &whole.caches.whereabouts;
        cache
            .get(|| async { Arc::new(whole.read_whereabouts().await) })
            .await
    }

    /// What was read last, however long ago, without waiting: for a page that
    /// has a deadline. Before the first reading only the configuration tells.
    #[must_use]
    pub fn last_whereabouts(&self) -> Arc<Clues> {
        let last = self.whole().caches.whereabouts.peek_at(None);
        last.map(|(_, clues)| clues).unwrap_or_default()
    }

    async fn read_whereabouts(&self) -> Clues {
        let dns = self.dns_cache.get(|| self.compare_dns());
        let (seen, (_, (published, unread)), dns, pool) = tokio::join!(
            self.caches.relations.get(|| self.discover()),
            self.caches.routes.get_at(SLOW_TTL, || async {
                let (published, unreadable) = self.read_routes().await;
                (Arc::new(published), !unreadable.is_empty())
            }),
            // A name server that does not answer is not waited for by all.
            tokio::time::timeout(self.limit, dns),
            async {
                match self.pool() {
                    Some(pool) => pool.machines().await.ok(),
                    None => None,
                }
            }
        );
        let mut clues = Clues::default();
        for host in &self.inventory {
            let address = host.address.as_deref().and_then(|at| at.parse().ok());
            clues.declared(&host.name, address);
        }
        for view in pool.into_iter().flat_map(|list| list.machines) {
            let machine = view.machine;
            let interfaces = machine.sample.into_iter().flat_map(|one| one.interfaces);
            let own = interfaces.filter(|one| one.valid() && !inner(&one.name));
            clues.held(&machine.name, own.map(|one| one.address));
        }
        for batch in &seen.batches {
            let rows = batch.rows.ready().into_iter().flatten();
            if batch.part == "records" {
                for row in rows {
                    if let Ok(ip) = row.to.name.parse() {
                        clues.resolves(&row.from.name, ip);
                    }
                }
            }
        }
        if let Ok(Section::Ready(dns)) = dns {
            for name in dns.names {
                for answer in name.answers {
                    if let DnsOutcome::Addresses(ips) = answer.outcome {
                        for ip in ips.iter().filter_map(|ip| ip.parse::<IpAddr>().ok()) {
                            clues.resolves(&name.name, ip);
                        }
                    }
                }
            }
        }
        for (id, cluster) in &seen.clusters {
            let own = seen.batches.iter().filter(|batch| batch.id == *id);
            let rows = own.filter_map(|batch| batch.rows.ready()).flatten();
            let runs = rows.filter(|row| {
                let machine = row.from.kind == "machine" && row.label == "runs";
                machine && row.layer == Layer::Compute
            });
            let machines: BTreeSet<String> = runs.map(|row| row.from.name.clone()).collect();
            clues.cluster(id, machines.into_iter().collect(), (**cluster).clone());
        }
        if seen.silent {
            clues.cluster_is_silent();
        }
        clues.published((*published).clone());
        if unread {
            clues.proxy_is_silent();
        }
        clues
    }

    /// The host that `[forward_auth.apps]` puts in front of a service.
    pub(crate) fn door_of_service(&self, id: &str) -> Option<&str> {
        self.door(|named| matches!(named, Resource::Service(own) if *own == id))
    }

    /// The host that it puts in front of a link, or of the service that the
    /// link is.
    pub(crate) fn door_of_link(&self, app: &App) -> Option<&str> {
        if app.source != AppSource::Declared {
            return None;
        }
        let slug = link_slug(&app.name);
        let link = self.door(|named| matches!(named, Resource::Link(own) if *own == slug));
        link.or_else(|| {
            let mut services = self.registry().iter();
            let service = services
                .find(|one| one.name == app.name && one.url.as_deref() == Some(app.url.as_str()));
            self.door_of_service(&service?.id)
        })
    }

    fn door(&self, is: impl Fn(&Resource<'_>) -> bool) -> Option<&str> {
        let mut entries = self.sign_in.apps.values();
        let entry = entries.find(|entry| entry.resource().is_some_and(|named| is(&named)))?;
        Some(&entry.host)
    }

    /// Whether this caller is told of the machines: their role is, or a rule
    /// lets them read the machines or the cluster.
    #[must_use]
    pub fn tells_machines(&self) -> bool {
        let read = [Capability::Machines, Capability::Cluster];
        let mut all = self.whole().services.iter().flat_map(|service| {
            let own = read.iter().filter(|one| service.capabilities.contains(one));
            own.map(|one| (service.id.as_str(), *one))
        });
        !self.sees_ruled_only() || all.any(|(id, one)| self.grants(id, Some(one), Level::Read))
    }

    /// `found` without an address that this caller is not given, nor a machine
    /// when they are not told of any.
    fn told(&self, mut found: Found, machines: bool) -> Found {
        found.opens = found.opens.filter(|url| !self.withholds(url));
        if !machines {
            found.machines.clear();
            found.declared = None;
        }
        found
    }

    /// `services` with where each runs and what opens it, for those that this
    /// caller may open (ADR 49).
    #[must_use]
    pub fn located(&self, mut services: Vec<ServiceStatus>, clues: &Clues) -> Vec<ServiceStatus> {
        let machines = self.tells_machines();
        for one in &mut services {
            let service = &one.service;
            if self.grants(&service.id, None, Level::Open) {
                let door = self.door_of_service(&service.id);
                one.found = self.told(clues.service(service, door), machines);
            }
            // The word of the operator may be the name of a machine.
            let word = one.service.runs_on.take();
            one.service.runs_on = word.filter(|word| machines || !clues.is_machine(word));
        }
        services
    }

    /// `apps` with where each runs and what opens it. One that this caller
    /// knows by its name alone has no address, and nothing is told of it.
    #[must_use]
    pub fn located_apps(&self, mut apps: Vec<App>, clues: &Clues) -> Vec<App> {
        let machines = self.tells_machines();
        for app in apps.iter_mut().filter(|app| !app.url.is_empty()) {
            let found = clues.at(Some(&app.url), self.door_of_link(app));
            app.found = self.told(found, machines);
        }
        apps
    }
}

#[cfg(test)]
mod tests;
