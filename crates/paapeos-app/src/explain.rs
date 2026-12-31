//! What a failed section says to a person: since when, and the machine or
//! store whose failure explains it, when the history and the registry know.

use crate::Service;
use paapeos_core::api::{
    Code, Infra, MachineLearning, Media, MediaSource, Monitoring, Network, Networking, Storage,
};
use paapeos_core::model::{time, Health};
use paapeos_core::projects::ProjectsView;
use paapeos_core::section::Failure;
use paapeos_core::service::{Capability, ServiceInfo};
use paapeos_core::topology::Topology;
use paapeos_core::Section;
use std::collections::BTreeMap;

/// Something whose failed sections can be explained. Each failure is given
/// the name of the thing whose section it is, when it has one.
pub(crate) trait Explain {
    fn each_failure(&mut self, f: &mut dyn FnMut(&str, &mut Failure));
}

fn section<T>(name: &str, section: &mut Section<T>, f: &mut dyn FnMut(&str, &mut Failure)) {
    if let Section::Failed(failure) = section {
        f(name, failure);
    }
}

fn sources(
    sections: &mut [paapeos_core::section::SourceOutcome],
    f: &mut dyn FnMut(&str, &mut Failure),
) {
    for outcome in sections {
        let name = outcome.source.clone();
        section(&name, &mut outcome.section, f);
    }
}

fn media_sources<T>(sources: &mut [MediaSource<T>], f: &mut dyn FnMut(&str, &mut Failure)) {
    for source in sources {
        let name = source.name.clone();
        section(&name, &mut source.data, f);
    }
}

fn net_sources<T>(
    sources: &mut [paapeos_core::api::NetSource<T>],
    f: &mut dyn FnMut(&str, &mut Failure),
) {
    for source in sources {
        let name = source.name.clone();
        section(&name, &mut source.data, f);
    }
}

impl Explain for Storage {
    fn each_failure(&mut self, f: &mut dyn FnMut(&str, &mut Failure)) {
        section("", &mut self.filesystems, f);
        section("", &mut self.pools, f);
        section("", &mut self.disks, f);
        section("", &mut self.claims, f);
        section("", &mut self.volumes, f);
        section("", &mut self.backups, f);
        sources(&mut self.sources, f);
    }
}

impl Explain for Infra {
    fn each_failure(&mut self, f: &mut dyn FnMut(&str, &mut Failure)) {
        section("", &mut self.machines, f);
        section("", &mut self.nodes, f);
        section("", &mut self.workloads, f);
        section("", &mut self.jobs, f);
        sources(&mut self.sources, f);
    }
}

impl Explain for Networking {
    fn each_failure(&mut self, f: &mut dyn FnMut(&str, &mut Failure)) {
        section("", &mut self.ports, f);
        section("", &mut self.health, f);
        net_sources(&mut self.bandwidth, f);
        net_sources(&mut self.speed_tests, f);
    }
}

impl Explain for Network {
    fn each_failure(&mut self, f: &mut dyn FnMut(&str, &mut Failure)) {
        section("", &mut self.dns, f);
        section("", &mut self.load_balancers, f);
        section("", &mut self.ingresses, f);
        sources(&mut self.sources, f);
        for filter in &mut self.filters {
            let name = filter.id.clone();
            section(&name, &mut filter.status, f);
        }
        for access in &mut self.access {
            let name = access.id.clone();
            section(&name, &mut access.peers, f);
            section(&name, &mut access.probe, f);
            section(&name, &mut access.keys, f);
        }
        for firewall in &mut self.firewalls {
            let name = firewall.id.clone();
            section(&name, &mut firewall.exposure, f);
            section(&name, &mut firewall.zones, f);
            section(&name, &mut firewall.rules, f);
            section(&name, &mut firewall.forwards, f);
            section(&name, &mut firewall.leases, f);
            section(&name, &mut firewall.certificates, f);
        }
    }
}

impl Explain for MachineLearning {
    fn each_failure(&mut self, f: &mut dyn FnMut(&str, &mut Failure)) {
        for source in &mut self.sources {
            let name = source.name.clone();
            section(&name, &mut source.models, f);
            section(&name, &mut source.transfers, f);
        }
    }
}

impl Explain for Media {
    fn each_failure(&mut self, f: &mut dyn FnMut(&str, &mut Failure)) {
        for server in &mut self.servers {
            let name = server.name.clone();
            section(&name, &mut server.libraries, f);
            section(&name, &mut server.playing, f);
        }
        media_sources(&mut self.downloads, f);
        media_sources(&mut self.wanted, f);
        media_sources(&mut self.requests, f);
        media_sources(&mut self.indexers, f);
        media_sources(&mut self.subtitles, f);
    }
}

impl Explain for Code {
    fn each_failure(&mut self, f: &mut dyn FnMut(&str, &mut Failure)) {
        for host in &mut self.hosts {
            let name = host.name.clone();
            section(&name, &mut host.repositories, f);
        }
    }
}

impl Explain for Monitoring {
    fn each_failure(&mut self, f: &mut dyn FnMut(&str, &mut Failure)) {
        section("", &mut self.alerts, f);
        section("", &mut self.checks, f);
        sources(&mut self.sources, f);
    }
}

impl Explain for Topology {
    fn each_failure(&mut self, f: &mut dyn FnMut(&str, &mut Failure)) {
        sources(&mut self.sources, f);
    }
}

impl Explain for ProjectsView {
    fn each_failure(&mut self, f: &mut dyn FnMut(&str, &mut Failure)) {
        for one in &mut self.projects {
            let name = one.host.clone();
            section(&name, &mut one.project, f);
        }
    }
}

fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        } else if !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

impl Service {
    fn service_named(&self, name: &str) -> Option<&ServiceInfo> {
        let name = name.trim();
        let same = |value: &str| value.eq_ignore_ascii_case(name);
        let exact = self
            .services
            .iter()
            .find(|service| same(&service.id) || same(&service.name) || same(&service.adapter))
            .or_else(|| {
                if name.eq_ignore_ascii_case("code host") {
                    self.services
                        .iter()
                        .find(|service| service.capabilities.contains(&Capability::Code))
                } else {
                    None
                }
            });
        if exact.is_some() {
            return exact;
        }
        let wanted = words(name);
        if wanted.is_empty() {
            return None;
        }
        let mut best: Option<(&ServiceInfo, (usize, usize))> = None;
        for service in &self.services {
            for form in [
                service.id.as_str(),
                service.name.as_str(),
                service.adapter.as_str(),
            ] {
                let own = words(form);
                if own.is_empty() || own.len() > wanted.len() {
                    continue;
                }
                if !own.iter().all(|word| wanted.contains(word)) {
                    continue;
                }
                let score = (
                    own.len(),
                    form.chars().filter(|c| c.is_alphanumeric()).count(),
                );
                if best.is_none_or(|(_, seen)| score > seen) {
                    best = Some((service, score));
                }
            }
        }
        best.map(|(service, _)| service)
    }

    /// Fills in what the history and the registry know of each failure: since
    /// when the service is down, and the machine or store that explains it.
    pub(crate) async fn explained<T: Explain>(&self, mut data: T) -> T {
        let mut any = false;
        data.each_failure(&mut |_, _| any = true);
        if !any {
            return data;
        }
        let infra = self.uncaused_infra().await;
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
        let storage = self.uncaused_storage().await;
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
        data.each_failure(&mut |hint, failure| {
            let service = failure
                .source()
                .and_then(|source| self.service_named(source))
                .or_else(|| {
                    if hint.is_empty() {
                        None
                    } else {
                        self.service_named(hint)
                    }
                });
            let Some(service) = service else {
                return;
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
        });
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Providers;
    use paapeos_core::model::{HealthSample, Library, Machine, Playback, Pool};
    use paapeos_core::ports::{
        HealthHistory, MachineProvider, MediaProvider, ProviderError, ProviderResult, Sourced,
    };
    use std::sync::Arc;

    struct OnNas;

    #[paapeos_core::async_trait]
    impl MachineProvider for OnNas {
        async fn machines(&self) -> ProviderResult<Vec<Machine>> {
            Ok(vec![Machine {
                name: "nas".into(),
                instance: "192.0.2.10:9100".into(),
                up: true,
                cpu_percent: None,
                memory_percent: None,
                memory_total_bytes: None,
                root_avail_bytes: None,
                root_size_bytes: None,
            }])
        }
        async fn filesystems(&self) -> ProviderResult<Vec<paapeos_core::model::Filesystem>> {
            Ok(Vec::new())
        }
        async fn pools(&self) -> ProviderResult<Vec<Pool>> {
            Ok(vec![Pool {
                machine: "nas".into(),
                name: "tank".into(),
                state: "suspended".into(),
                size_bytes: None,
                free_bytes: None,
            }])
        }
    }

    struct DownPlex;

    #[paapeos_core::async_trait]
    impl MediaProvider for DownPlex {
        fn name(&self) -> String {
            "Plex".into()
        }
        async fn libraries(&self) -> ProviderResult<Vec<Library>> {
            Err(ProviderError::Timeout("timed out".into()))
        }
        async fn playing(&self) -> ProviderResult<Vec<Playback>> {
            Err(ProviderError::Timeout("timed out".into()))
        }
    }

    struct Stop;

    #[paapeos_core::async_trait]
    impl HealthHistory for Stop {
        async fn record(&self, _unix: u64, _samples: &[(String, Health)]) -> ProviderResult<()> {
            Ok(())
        }
        async fn history(&self, service: &str, _limit: usize) -> ProviderResult<Vec<HealthSample>> {
            if service != "plex" {
                return Ok(Vec::new());
            }
            Ok(vec![
                HealthSample {
                    at: time::rfc3339(200),
                    health: Health::Down,
                },
                HealthSample {
                    at: time::rfc3339(100),
                    health: Health::Up,
                },
            ])
        }
        async fn prune(&self, _before: u64) -> ProviderResult<usize> {
            Ok(0)
        }
    }

    #[tokio::test]
    async fn a_failure_on_a_stopped_store_is_caused_by_it_and_dated_from_the_history() {
        let providers = Providers {
            machines: vec![Sourced::new("metrics", Arc::new(OnNas))],
            media: vec![Sourced::new("plex", Arc::new(DownPlex))],
            ..Providers::default()
        };
        let service = Service::new(providers, Vec::new(), std::time::Duration::from_millis(500))
            .with_services(vec![ServiceInfo {
                place: None,
                id: "plex".into(),
                name: "Plex".into(),
                adapter: "plex".into(),
                capabilities: Vec::new(),
                modules: Vec::new(),
                url: None,
                url_is_page: true,
                runs_on: Some("nas".into()),
                health_url: None,
            }])
            .with_history(Arc::new(Stop), Some(std::time::Duration::from_secs(86_400)));
        let media = service.media().await;
        let failure = media.servers[0].playing.failure().expect("it failed");
        assert_eq!(failure.message, "timed out", "the technical words stay");
        assert_eq!(failure.cause.as_deref(), Some("nas · tank"));
        assert_eq!(failure.since.as_deref(), Some(time::rfc3339(200).as_str()));
    }
}
