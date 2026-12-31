//! What a failed section says to a person: since when, and the machine or
//! store whose failure explains it, when the history and the registry know.

use crate::Service;
use paapeos_core::api::{
    Code, Infra, MachineLearning, Media, MediaSource, Monitoring, Network, Networking, Storage,
};
use paapeos_core::model::{time, Capability, Health};
use paapeos_core::projects::ProjectsView;
use paapeos_core::section::Failure;
use paapeos_core::service::ServiceInfo;
use paapeos_core::topology::Topology;
use paapeos_core::Section;
use std::collections::BTreeMap;

/// Something whose failed sections can be explained.
pub(crate) trait Explain {
    fn failures(&mut self) -> Vec<&mut Failure>;
}

fn section<T>(section: &mut Section<T>, out: &mut Vec<&mut Failure>) {
    if let Section::Failed(failure) = section {
        out.push(failure);
    }
}

fn sources(sections: &mut [paapeos_core::section::SourceOutcome], out: &mut Vec<&mut Failure>) {
    for outcome in sections {
        section(&mut outcome.section, out);
    }
}

fn media_sources<T>(sources: &mut [MediaSource<T>], out: &mut Vec<&mut Failure>) {
    for source in sources {
        section(&mut source.data, out);
    }
}

fn net_sources<T>(sources: &mut [paapeos_core::api::NetSource<T>], out: &mut Vec<&mut Failure>) {
    for source in sources {
        section(&mut source.data, out);
    }
}

impl Explain for Storage {
    fn failures(&mut self) -> Vec<&mut Failure> {
        let mut out = Vec::new();
        section(&mut self.filesystems, &mut out);
        section(&mut self.pools, &mut out);
        section(&mut self.disks, &mut out);
        section(&mut self.claims, &mut out);
        section(&mut self.volumes, &mut out);
        sources(&mut self.sources, &mut out);
        out
    }
}

impl Explain for Infra {
    fn failures(&mut self) -> Vec<&mut Failure> {
        let mut out = Vec::new();
        section(&mut self.machines, &mut out);
        section(&mut self.nodes, &mut out);
        section(&mut self.workloads, &mut out);
        section(&mut self.jobs, &mut out);
        sources(&mut self.sources, &mut out);
        out
    }
}

impl Explain for Networking {
    fn failures(&mut self) -> Vec<&mut Failure> {
        let mut out = Vec::new();
        section(&mut self.ports, &mut out);
        section(&mut self.health, &mut out);
        net_sources(&mut self.bandwidth, &mut out);
        net_sources(&mut self.speed_tests, &mut out);
        out
    }
}

impl Explain for Network {
    fn failures(&mut self) -> Vec<&mut Failure> {
        let mut out = Vec::new();
        section(&mut self.dns, &mut out);
        section(&mut self.load_balancers, &mut out);
        section(&mut self.ingresses, &mut out);
        sources(&mut self.sources, &mut out);
        for filter in &mut self.filters {
            section(&mut filter.status, &mut out);
        }
        for access in &mut self.access {
            section(&mut access.peers, &mut out);
            section(&mut access.probe, &mut out);
            section(&mut access.keys, &mut out);
        }
        for firewall in &mut self.firewalls {
            section(&mut firewall.exposure, &mut out);
            section(&mut firewall.zones, &mut out);
            section(&mut firewall.rules, &mut out);
            section(&mut firewall.forwards, &mut out);
            section(&mut firewall.leases, &mut out);
            section(&mut firewall.certificates, &mut out);
        }
        out
    }
}

impl Explain for MachineLearning {
    fn failures(&mut self) -> Vec<&mut Failure> {
        let mut out = Vec::new();
        for source in &mut self.sources {
            section(&mut source.models, &mut out);
            section(&mut source.transfers, &mut out);
        }
        out
    }
}

impl Explain for Media {
    fn failures(&mut self) -> Vec<&mut Failure> {
        let mut out = Vec::new();
        for server in &mut self.servers {
            section(&mut server.libraries, &mut out);
            section(&mut server.playing, &mut out);
        }
        media_sources(&mut self.downloads, &mut out);
        media_sources(&mut self.wanted, &mut out);
        media_sources(&mut self.requests, &mut out);
        media_sources(&mut self.indexers, &mut out);
        media_sources(&mut self.subtitles, &mut out);
        out
    }
}

impl Explain for Code {
    fn failures(&mut self) -> Vec<&mut Failure> {
        let mut out = Vec::new();
        for host in &mut self.hosts {
            section(&mut host.repositories, &mut out);
        }
        out
    }
}

impl Explain for Monitoring {
    fn failures(&mut self) -> Vec<&mut Failure> {
        let mut out = Vec::new();
        section(&mut self.alerts, &mut out);
        section(&mut self.checks, &mut out);
        sources(&mut self.sources, &mut out);
        out
    }
}

impl Explain for Topology {
    fn failures(&mut self) -> Vec<&mut Failure> {
        let mut out = Vec::new();
        sources(&mut self.sources, &mut out);
        out
    }
}

impl Explain for ProjectsView {
    fn failures(&mut self) -> Vec<&mut Failure> {
        let mut out = Vec::new();
        for one in &mut self.projects {
            section(&mut one.project, &mut out);
        }
        out
    }
}

impl Service {
    fn service_named(&self, name: &str) -> Option<&ServiceInfo> {
        let name = name.trim();
        let same = |value: &str| value.eq_ignore_ascii_case(name);
        self.services
            .iter()
            .find(|service| same(&service.id) || same(&service.name) || same(&service.adapter))
            .or_else(|| {
                (name.eq_ignore_ascii_case("code host"))
                    .then(|| {
                        self.services
                            .iter()
                            .find(|service| service.capabilities.contains(&Capability::Code))
                    })
                    .flatten()
            })
    }

    /// Fills in what the history and the registry know of each failure: since
    /// when the service is down, and the machine or store that explains it.
    pub(crate) async fn explained<T: Explain>(&self, mut data: T) -> T {
        {
            let failures = data.failures();
            if failures.is_empty() {
                return data;
            }
        }
        let infra = self.infra().await;
        let down_machines: Vec<String> = infra
            .machines
            .ready()
            .map(|machines| {
                machines
                    .iter()
                    .filter(|machine| !machine.up)
                    .map(|machine| machine.name.clone())
                    .collect()
            })
            .unwrap_or_default();
        let storage = self.storage().await;
        let down_stores: Vec<(String, String)> = storage
            .pools
            .ready()
            .map(|pools| {
                pools
                    .iter()
                    .filter(|pool| pool.health() == Health::Down)
                    .map(|pool| (pool.machine.clone(), pool.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let located = self.services().await;
        let mut causes: BTreeMap<String, String> = BTreeMap::new();
        for status in &located {
            let mut machines = status.found.machines.clone();
            if machines.is_empty() {
                if let Some(word) = status.service.runs_on.as_deref() {
                    machines.push(word.to_string());
                }
            }
            for machine in &machines {
                let cause = down_machines
                    .iter()
                    .find(|down| down.eq_ignore_ascii_case(machine))
                    .cloned()
                    .or_else(|| {
                        down_stores
                            .iter()
                            .find(|(on, _)| on.eq_ignore_ascii_case(machine))
                            .map(|(on, store)| format!("{on} · {store}"))
                    });
                let Some(cause) = cause else {
                    continue;
                };
                for key in [
                    status.service.id.clone(),
                    status.service.name.clone(),
                    format!("service:{}", status.service.id),
                ] {
                    causes.insert(key.to_lowercase(), cause.clone());
                }
            }
        }
        let mut since: BTreeMap<String, String> = BTreeMap::new();
        for service in &self.services {
            if let Some(at) = self.stopped_since(&service.id).await {
                since.insert(service.id.clone(), time::rfc3339(at));
            }
        }
        for failure in data.failures() {
            let Some(source) = failure.source() else {
                continue;
            };
            let Some(service) = self.service_named(source) else {
                continue;
            };
            if failure.since.is_none() {
                failure.since = since.get(&service.id).cloned();
            }
            if failure.cause.is_none() {
                failure.cause = causes
                    .iter()
                    .find(|(key, _)| {
                        key.eq_ignore_ascii_case(&service.id)
                            || key.eq_ignore_ascii_case(&service.name)
                            || key.eq_ignore_ascii_case(&format!("service:{}", service.id))
                    })
                    .map(|(_, cause)| cause.clone());
            }
        }
        data
    }
}
