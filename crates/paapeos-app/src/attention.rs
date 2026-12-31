//! What needs attention, for the overview and to be told without anybody
//! looking (ADR 63).
//!
//! The overview shows the items. Telling a change needs more: which part of
//! which source said it, when that part was read, whether it answered, and a
//! name of the condition that stays the same while it lasts. [`List`] gathers
//! both from the same answers, so no service is asked twice. [`measured`]
//! takes from them the numbers that are kept over time (ADR 88).

use crate::alerts::{Known, Told};
use crate::screens::history::Thing;
use crate::sign_in::{Of, SignIn};
use crate::workloads::Unhealthy;
use crate::{same_address, Attention, AttentionKind, Dns, Overview};
use paapeos_core::exposure::certs::{Issued, IssuedState, ENDS_SOON};
use paapeos_core::exposure::reach::SignInState;
use paapeos_core::exposure::Certificates;
use paapeos_core::model::{
    machine_state, time, Agent, Alert, App, AppSource, Check, ClusterNode, Disk, DnsOutcome,
    Health, Jobs, LostAlert, Machine, MachineFacts, Module, Pool,
};
use paapeos_core::pool::Connectivity;
use paapeos_core::ports::{Measure, MeasureKey};
use paapeos_core::section::SourceOutcome;
use paapeos_core::service::ServiceInfo;
use paapeos_core::Section;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::time::Instant;

/// What each source gave for one part, before the answers are joined.
pub(crate) type Asked<T> = Vec<(String, Section<T>)>;

/// One part of one source at one reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Part {
    /// Which, such as `disks@metrics`.
    pub id: String,
    /// When it was read: a reading that is reused is one sample, not two.
    pub at: Instant,
    /// Whether it answered.
    pub answered: bool,
    /// The machines the same source says are up at this reading, for a part
    /// whose conditions are of a machine.
    pub up: Vec<String>,
}

/// One condition a part spoke of.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Found {
    /// The condition's name, the same while it lasts.
    pub key: String,
    /// The [`Part`] that reported it.
    pub part: String,
    /// The item, or `None` when the part answered but cannot say how this
    /// one is: then what was told of it stays as it is.
    pub item: Option<Attention>,
    /// The service whose outage this is, when it is one.
    pub outage_of: Option<String>,
    /// The machine it is in, when the same source lists one by that name:
    /// while that one is away, silence about the condition says nothing.
    pub machine: Option<String>,
    /// The thing that stopped, the same whichever source says it, when it is
    /// a thing and that is what is said of it.
    pub about: Option<String>,
}

/// The overview, and what telling its changes needs.
#[derive(Clone)]
pub(crate) struct Looked {
    pub overview: Overview,
    pub found: std::sync::Arc<Vec<Found>>,
    pub parts: std::sync::Arc<Vec<Part>>,
    pub measured: std::sync::Arc<Vec<(MeasureKey, f32)>>,
    /// The alerts and the checks of the same reading: what is over leaves
    /// the overview and the monitoring together.
    pub monitoring: paapeos_core::api::Monitoring,
    /// The machines once, with what every source of the same reading says of
    /// each.
    pub machines: Vec<crate::screens::machines::Known>,
}

/// The share of `size` that `free` leaves in use, from 0 to 100.
#[expect(clippy::cast_precision_loss, reason = "a percentage")]
fn used(size: Option<u64>, free: Option<u64>) -> Option<f64> {
    let (size, free) = (size.filter(|size| *size > 0)?, free?);
    Some(size.saturating_sub(free) as f64 / size as f64 * 100.0)
}

/// The numbers of one reading that are kept over time, each under the source
/// that said it. What a source did not say is not recorded, and a check that
/// failed had no answer to time.
pub(crate) fn measured(
    machines: &Asked<Vec<Machine>>,
    pools: &Asked<Vec<Pool>>,
    disks: &Asked<Vec<Disk>>,
    checks: &Asked<Vec<Check>>,
) -> Vec<(MeasureKey, f32)> {
    fn ready<T>(asked: &Asked<Vec<T>>) -> impl Iterator<Item = (&str, &T)> {
        asked.iter().flat_map(|(source, section)| {
            let items = section.ready().into_iter().flatten();
            items.map(move |item| (source.as_str(), item))
        })
    }
    let mut kept = Vec::new();
    let mut keep = |source: &str, thing: Thing<'_>, measure, value: Option<f64>| {
        if let Some(value) = value {
            #[expect(clippy::cast_possible_truncation, reason = "kept in 4 bytes")]
            kept.push((thing.key(source, measure), value as f32));
        }
    };
    for (source, machine) in ready(machines).filter(|(_, machine)| machine.up) {
        let thing = Thing::Machine(&machine.name);
        keep(source, thing, Measure::Processor, machine.cpu_percent);
        keep(source, thing, Measure::Memory, machine.memory_percent);
        let root = used(machine.root_size_bytes, machine.root_avail_bytes);
        keep(source, thing, Measure::Disk, root);
    }
    for (source, pool) in ready(pools) {
        let thing = Thing::Pool {
            machine: &pool.machine,
            name: &pool.name,
        };
        let space = used(pool.size_bytes, pool.free_bytes);
        keep(source, thing, Measure::Used, space);
    }
    for (source, check) in ready(checks).filter(|(_, check)| check.healthy) {
        let thing = Thing::Check {
            group: &check.group,
            name: &check.name,
        };
        #[expect(clippy::cast_precision_loss, reason = "milliseconds")]
        let response = check.response_ms.map(|ms| ms as f64);
        keep(source, thing, Measure::Response, response);
    }
    // Last, so that a server with more series than are kept loses these first.
    for (source, disk) in ready(disks) {
        let thing = Thing::Disk {
            machine: &disk.machine,
            device: &disk.device,
        };
        keep(
            source,
            thing,
            Measure::Temperature,
            disk.temperature_celsius,
        );
    }
    kept
}

/// The name of a condition: words a person recognises, and enough of a hash
/// of all that tells it apart (two alerts of one name, a title with no
/// letter a slug keeps).
fn key(kind: AttentionKind, title: &str, part: &str, apart: &str) -> String {
    let kind = kind.text_key().trim_start_matches("attention.");
    let mut slug = String::new();
    for c in title.chars().take(60) {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let digest = Sha256::digest([kind, part, title, apart].join("\0").as_bytes());
    let hash: String = digest[..4].iter().map(|b| format!("{b:02x}")).collect();
    match slug.trim_end_matches('-') {
        "" => format!("{kind}-{hash}"),
        slug => format!("{kind}-{slug}-{hash}"),
    }
}

fn part_id(part: &str, source: &str) -> String {
    format!("{part}@{source}")
}

/// The items of the overview's list and the conditions behind them.
pub(crate) struct List<'a> {
    services: &'a [ServiceInfo],
    /// What the sources speak of, to tell what each item is about.
    known: Known<'a>,
    pub items: Vec<Attention>,
    pub found: Vec<Found>,
    pub parts: Vec<Part>,
    /// The sources an item says are failing, with why.
    failing: BTreeMap<String, String>,
}

/// Where a condition comes from, besides its item.
struct Origin<'a> {
    part: String,
    /// What tells it from another with the same title.
    apart: &'a str,
    outage_of: Option<String>,
}

/// One part of one source that says how storage is.
struct Storage<'s> {
    part: &'s str,
    source: &'s str,
    /// The machines that source lists, up or down.
    listed: Vec<&'s str>,
}

impl<'a> List<'a> {
    pub fn new(services: &'a [ServiceInfo]) -> List<'a> {
        List {
            services,
            known: Known {
                services,
                ..Known::default()
            },
            items: Vec::new(),
            found: Vec::new(),
            parts: Vec::new(),
            failing: BTreeMap::new(),
        }
    }

    /// The same list, that knows what the sources speak of.
    pub fn knowing(mut self, known: Known<'a>) -> List<'a> {
        self.known = known;
        self
    }

    /// The id of what `item` says stopped, the same whichever source says
    /// it; `None` for what is no thing that stops.
    fn about(&self, item: &Attention, service: Option<&String>) -> Option<String> {
        if let Some(id) = service {
            return Some(format!("service:{id}"));
        }
        let title = item.title.as_str();
        let thing = match item.kind {
            AttentionKind::Machine => Known::machine(title),
            AttentionKind::Check => self.known.check(&item.detail, title),
            AttentionKind::App => self.known.app(title, Some(&item.detail)),
            AttentionKind::Agent => self.known.app(title, None),
            AttentionKind::Storage => Known::stored(title),
            AttentionKind::Job | AttentionKind::Workload => Known::work(title),
            _ => return None,
        };
        Some(thing.id)
    }

    fn part(&mut self, id: String, at: Instant, answered: bool) {
        self.parts.push(Part {
            id,
            at,
            answered,
            up: Vec::new(),
        });
    }

    /// Every source of `asked` as a part read at `at`.
    fn parts_of<T>(&mut self, part: &str, asked: &Asked<T>, at: Instant) {
        for (source, section) in asked {
            self.part(part_id(part, source), at, section.ready().is_some());
        }
    }

    fn add(&mut self, mut item: Attention, origin: Origin<'_>) {
        let key = key(item.kind, &item.title, &origin.part, origin.apart);
        let about = self.about(&item, origin.outage_of.as_ref());
        item.id = about.clone().unwrap_or_else(|| key.clone());
        self.found.push(Found {
            key,
            part: origin.part,
            item: Some(item.clone()),
            outage_of: origin.outage_of,
            machine: None,
            about,
        });
        self.items.push(item);
    }

    /// A condition its source cannot say anything of now: named as
    /// [`add`](Self::add) would.
    fn cannot_tell(&mut self, kind: AttentionKind, title: &str, origin: Origin<'_>) {
        self.found.push(Found {
            key: key(kind, title, &origin.part, origin.apart),
            part: origin.part,
            item: None,
            outage_of: None,
            machine: None,
            about: None,
        });
    }

    /// A part that failed altogether, named by the part.
    pub fn failed_part<T>(
        &mut self,
        part: &str,
        error: Option<&str>,
        module: Module,
        of: &Asked<T>,
    ) {
        let Some(error) = error else {
            return;
        };
        let failed: Vec<&(String, Section<T>)> = of
            .iter()
            .filter(|(_, section)| section.failure().is_some())
            .collect();
        for (source, section) in &failed {
            let why = section.error().unwrap_or(error).to_string();
            self.failing.entry(source.clone()).or_insert(why);
        }
        let source = match failed.as_slice() {
            [(only, _)] => Some(only.clone()),
            _ => None,
        };
        self.items.push(Attention {
            kind: AttentionKind::Provider,
            severity: Health::Degraded,
            title: part.to_string(),
            detail: error.to_string(),
            module,
            suggestion: None,
            // Of one source alone, it is that service that stopped.
            id: source
                .as_ref()
                .map(|source| format!("service:{source}"))
                .unwrap_or_default(),
            source,
            ..Attention::default()
        });
    }

    /// Apps that could not be read at all, from their `sources`.
    pub fn failed_apps<'s>(
        &mut self,
        apps: &Section<Vec<App>>,
        sources: impl Iterator<Item = &'s str>,
    ) {
        let Some(error) = apps.error() else {
            return;
        };
        let sources: Vec<&str> = sources.collect();
        for source in &sources {
            self.failing
                .entry((*source).to_string())
                .or_insert_with(|| error.to_string());
        }
        let source = match sources.as_slice() {
            [only] => Some((*only).to_string()),
            _ => None,
        };
        self.items.push(Attention {
            kind: AttentionKind::Provider,
            severity: Health::Degraded,
            title: "apps".to_string(),
            detail: error.to_string(),
            module: Module::Apps,
            suggestion: None,
            id: source
                .as_ref()
                .map(|source| format!("service:{source}"))
                .unwrap_or_default(),
            source,
            ..Attention::default()
        });
    }

    /// Items for the sources that failed while others answered: a part that
    /// failed altogether is reported by the part itself.
    pub fn partial_failures(
        &mut self,
        outcomes: &[SourceOutcome],
        module_of: impl Fn(&str) -> Module,
    ) {
        for outcome in outcomes {
            let Some(failure) = outcome.section.failure() else {
                continue;
            };
            let others_answered = outcomes
                .iter()
                .any(|other| other.part == outcome.part && other.section.ready().is_some());
            if !others_answered {
                continue;
            }
            self.failing
                .entry(outcome.source.clone())
                .or_insert_with(|| failure.message.clone());
            self.items.push(Attention {
                kind: AttentionKind::Provider,
                severity: Health::Degraded,
                title: format!("{} · {}", outcome.source, outcome.part),
                detail: failure.message.clone(),
                module: module_of(&outcome.part),
                suggestion: None,
                source: Some(outcome.source.clone()),
                id: format!("service:{}", outcome.source),
                ..Attention::default()
            });
        }
    }

    /// The failing sources as conditions: one for each source, however many
    /// of its parts the list names. A source with a failure the list does
    /// not name is not told as well again.
    pub fn failing_sources(&mut self, outcomes: &[SourceOutcome], at: Instant) {
        let mut sources: BTreeMap<&str, bool> = BTreeMap::new();
        for outcome in outcomes {
            *sources.entry(&outcome.source).or_default() |= outcome.section.failure().is_some();
        }
        for (source, failed) in sources {
            let part = part_id("provider", source);
            self.part(part.clone(), at, true);
            let named = self.failing.get(source);
            if !failed && named.is_none() {
                continue;
            }
            let module = self
                .services
                .iter()
                .find(|service| service.id == source)
                .and_then(|service| service.modules.first().copied())
                .unwrap_or(Module::Services);
            let item = named.map(|why| Attention {
                kind: AttentionKind::Provider,
                severity: Health::Degraded,
                title: source.to_string(),
                detail: why.clone(),
                module,
                suggestion: None,
                source: Some(source.to_string()),
                id: format!("service:{source}"),
                ..Attention::default()
            });
            self.found.push(Found {
                key: key(AttentionKind::Provider, source, &part, ""),
                part,
                item,
                outage_of: Some(source.to_string()),
                machine: None,
                about: None,
            });
        }
    }

    /// The alerts that fire, as they are told ([`crate::alerts::tell`]).
    pub fn alerts(&mut self, asked: &Asked<Vec<Told>>, at: Instant) {
        self.parts_of("alerts", asked, at);
        for (source, alerts) in asked {
            for told in alerts.ready().into_iter().flatten() {
                let item = alert_item(&told.alert, source);
                self.found.push(Found {
                    key: alert_key(&told.alert, source),
                    part: part_id("alerts", source),
                    item: Some(item.clone()),
                    outage_of: None,
                    machine: None,
                    about: told.stopped.clone(),
                });
                self.items.push(item);
            }
        }
    }

    /// The alerts whose source does not answer: shown as not known since it
    /// last did, and told to nobody again.
    pub fn lost(&mut self, lost: &[LostAlert]) {
        self.items.extend(lost.iter().map(|one| Attention {
            severity: Health::Unknown,
            known_until: Some(one.known_until.clone()),
            ..alert_item(&one.alert, &one.source)
        }));
    }

    /// The machines that are down, with what the cluster and the pool know of
    /// each: a machine that is up in the cluster or through its agent is not
    /// down because its measures are missing.
    pub fn machines_with(
        &mut self,
        asked: &Asked<Vec<Machine>>,
        nodes: &[ClusterNode],
        agents: &[(String, Connectivity)],
        at: Instant,
    ) {
        self.parts_of("machines", asked, at);
        for (source, machines) in asked {
            for machine in machines.ready().into_iter().flatten() {
                let facts = MachineFacts {
                    monitor: Some(machine.reading_health()),
                    node: nodes
                        .iter()
                        .find(|node| node.name.eq_ignore_ascii_case(&machine.name))
                        .map(|node| node.ready),
                    agent: agents
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case(&machine.name))
                        .map(|(_, connectivity)| *connectivity),
                    reading_age: None,
                };
                if machine_state(facts).health != Health::Down {
                    continue;
                }
                self.add(
                    Attention {
                        kind: AttentionKind::Machine,
                        severity: Health::Down,
                        title: machine.name.clone(),
                        detail: machine.instance.clone(),
                        module: Module::Infra,
                        suggestion: None,
                        source: Some(source.clone()),
                        ..Attention::default()
                    },
                    Origin {
                        part: part_id("machines", source),
                        apart: &machine.instance,
                        outage_of: None,
                    },
                );
            }
        }
    }

    /// The checks that fail at `now`. One that has not run for more than its
    /// period says nothing of now: it is not known since it last did.
    pub fn checks(&mut self, asked: &Asked<Vec<Check>>, now: u64, at: Instant) {
        self.parts_of("checks", asked, at);
        for (source, checks) in asked {
            for check in checks.ready().into_iter().flatten() {
                if check.old(now).is_some() {
                    let origin = Origin {
                        part: part_id("checks", source),
                        apart: &check.group,
                        outage_of: None,
                    };
                    self.cannot_tell(AttentionKind::Check, &check.name, origin);
                    if !check.healthy {
                        self.items.push(Attention {
                            kind: AttentionKind::Check,
                            title: check.name.clone(),
                            detail: check.group.clone(),
                            module: Module::Monitoring,
                            source: Some(source.clone()),
                            id: self.known.check(&check.group, &check.name).id,
                            known_until: check.checked_at.clone(),
                            ..Attention::default()
                        });
                    }
                    continue;
                }
                if check.healthy {
                    continue;
                }
                self.add(
                    Attention {
                        kind: AttentionKind::Check,
                        severity: Health::Down,
                        title: check.name.clone(),
                        detail: check.group.clone(),
                        module: Module::Monitoring,
                        suggestion: None,
                        source: Some(source.clone()),
                        ..Attention::default()
                    },
                    Origin {
                        part: part_id("checks", source),
                        apart: &check.group,
                        outage_of: None,
                    },
                );
            }
        }
    }

    /// The service at the address `url`: the one named `name` there, or
    /// whichever is.
    fn service_at(&self, name: &str, url: &str) -> Option<&'a ServiceInfo> {
        let at = |service: &&ServiceInfo| {
            let own = service.url.as_deref();
            own.is_some_and(|own| same_address(own, url))
        };
        self.services
            .iter()
            .find(|service| service.name == name && service.url.as_deref() == Some(url))
            .or_else(|| self.services.iter().find(at))
    }

    /// The apps that do not answer. `discovered` says whether every source
    /// of apps answered; `ruled` whether a link has a rule of its own, which
    /// the service's does not stand for.
    pub fn apps(
        &mut self,
        apps: &Section<Vec<App>>,
        discovered: bool,
        found_by: Option<&str>,
        at: Instant,
        ruled: impl Fn(&str) -> bool,
    ) {
        if apps.is_configured() {
            self.part("apps".to_string(), at, apps.ready().is_some());
            self.part("apps.discovered".to_string(), at, discovered);
        }
        for app in apps.ready().into_iter().flatten() {
            let service = self.service_at(&app.name, &app.url).map(|s| s.id.clone());
            let origin = Origin {
                part: match app.source {
                    AppSource::Discovered => "apps.discovered".to_string(),
                    _ => "apps".to_string(),
                },
                apart: &app.url,
                outage_of: service.clone(),
            };
            let source = match app.source {
                _ if ruled(&app.name) => None,
                AppSource::Discovered => service.or_else(|| found_by.map(str::to_string)),
                _ => service,
            };
            match app.health {
                Health::Down => self.add(
                    Attention {
                        kind: AttentionKind::App,
                        severity: Health::Degraded,
                        title: app.name.clone(),
                        detail: app.url.clone(),
                        module: Module::Apps,
                        suggestion: None,
                        source,
                        ..Attention::default()
                    },
                    origin,
                ),
                Health::Unknown => self.cannot_tell(AttentionKind::App, &app.name, origin),
                _ => {}
            }
        }
    }

    pub fn agents(&mut self, agents: &Section<Vec<Agent>>, at: Instant) {
        if agents.is_configured() {
            self.part("agents".to_string(), at, agents.ready().is_some());
        }
        if let Some(error) = agents.error() {
            self.items.push(Attention {
                kind: AttentionKind::Provider,
                severity: Health::Degraded,
                title: "agents".to_string(),
                detail: error.to_string(),
                module: Module::Agents,
                suggestion: None,
                source: None,
                ..Attention::default()
            });
        }
        for agent in agents.ready().into_iter().flatten() {
            let service = agent
                .url
                .as_deref()
                .and_then(|url| self.service_at(&agent.name, url))
                .map(|service| service.id.clone());
            let runs_on = agent
                .workload
                .as_ref()
                .map(|w| w.source.clone())
                .or_else(|| {
                    let reference = agent.workload_ref.as_deref()?;
                    let (source, _, _) = paapeos_core::config::agent_workload(reference)?;
                    source.map(str::to_string)
                });
            let origin = Origin {
                part: "agents".to_string(),
                apart: "",
                outage_of: service.clone(),
            };
            // Who is told must read both; one source cannot say two, so
            // then only who has nothing hidden is.
            let source = match (service, runs_on) {
                (Some(service), Some(runs_on)) if service != runs_on => None,
                (service, runs_on) => service.or(runs_on),
            };
            match agent.health {
                Health::Down | Health::Degraded => self.add(
                    Attention {
                        kind: AttentionKind::Agent,
                        severity: agent.health,
                        title: agent.name.clone(),
                        detail: agent.workload_ref.clone().unwrap_or_default(),
                        module: Module::Agents,
                        suggestion: None,
                        source,
                        ..Attention::default()
                    },
                    origin,
                ),
                // Its workload's source is away, so nobody knows.
                Health::Unknown => self.cannot_tell(AttentionKind::Agent, &agent.name, origin),
                Health::Up => {}
            }
        }
    }

    pub fn dns(&mut self, dns: &Section<Dns>, at: Instant) {
        if dns.is_configured() {
            self.part("dns".to_string(), at, dns.ready().is_some());
        }
        let Some(dns) = dns.ready() else {
            return;
        };
        let origin = |apart| Origin {
            part: "dns".to_string(),
            apart,
            outage_of: None,
        };
        for resolver in &dns.resolvers {
            match resolver.health {
                Health::Down => self.add(
                    Attention {
                        kind: AttentionKind::Dns,
                        severity: Health::Down,
                        title: resolver.name.clone(),
                        detail: resolver.address.clone(),
                        module: Module::Network,
                        suggestion: None,
                        source: None,
                        ..Attention::default()
                    },
                    origin("resolver"),
                ),
                Health::Unknown => {
                    self.cannot_tell(AttentionKind::Dns, &resolver.name, origin("resolver"));
                }
                _ => {}
            }
        }
        for name in &dns.names {
            if !matches!(name.health, Health::Down | Health::Degraded) {
                continue;
            }
            // A server that is down is reported once, not once per name.
            let missing: Vec<&str> = name
                .answers
                .iter()
                .filter(|answer| !matches!(answer.outcome, DnsOutcome::Addresses(_)))
                .filter(|answer| {
                    dns.resolvers
                        .iter()
                        .any(|r| r.name == answer.resolver && r.health != Health::Down)
                })
                .map(|answer| answer.resolver.as_str())
                .collect();
            if name.health == Health::Down && missing.is_empty() {
                self.cannot_tell(AttentionKind::Dns, &name.name, origin("name"));
                continue;
            }
            self.add(
                Attention {
                    kind: AttentionKind::Dns,
                    severity: Health::Degraded,
                    title: name.name.clone(),
                    detail: missing.join(", "),
                    module: Module::Network,
                    suggestion: None,
                    source: None,
                    ..Attention::default()
                },
                origin("name"),
            );
        }
    }

    /// Scheduled jobs whose latest run failed, and failed runs no scheduled
    /// job stands for. A failing source is not repeated here: the Infra
    /// screen shows it.
    pub fn jobs(&mut self, asked: &Asked<Jobs>, at: Instant) {
        self.parts_of("jobs", asked, at);
        for (source, jobs) in asked {
            let Some(jobs) = jobs.ready() else {
                continue;
            };
            let scheduled = jobs
                .scheduled
                .iter()
                .filter(|job| job.health() == Health::Down)
                .map(|job| ("scheduled", &job.namespace, &job.name, &job.last_failure));
            let runs = jobs
                .failed
                .iter()
                .filter(|job| job.owner.is_none())
                .map(|job| ("run", &job.namespace, &job.name, &job.reason));
            for (apart, namespace, name, detail) in scheduled.chain(runs) {
                self.add(
                    Attention {
                        kind: AttentionKind::Job,
                        severity: Health::Degraded,
                        title: format!("{namespace}/{name}"),
                        detail: detail.clone().unwrap_or_default(),
                        module: Module::Infra,
                        suggestion: None,
                        source: Some(source.clone()),
                        ..Attention::default()
                    },
                    Origin {
                        part: part_id("jobs", source),
                        apart,
                        outage_of: None,
                    },
                );
            }
        }
    }

    /// Pools that are not online, of the `machines` the same sources list.
    pub fn pools(&mut self, asked: &Asked<Vec<Pool>>, machines: &Asked<Vec<Machine>>, at: Instant) {
        for (source, pools) in asked {
            let storage = self.storage_of("pools", source, pools, machines, at);
            for pool in pools.ready().into_iter().flatten() {
                let (health, state) = (pool.health(), pool.state.clone());
                self.stored(&storage, &pool.machine, &pool.name, health, state);
            }
        }
    }

    /// Disks that are not healthy, of the `machines` the same sources list.
    /// One whose report is old at `now` says nothing of now.
    pub fn disks(
        &mut self,
        asked: &Asked<Vec<Disk>>,
        machines: &Asked<Vec<Machine>>,
        now: u64,
        at: Instant,
    ) {
        for (source, disks) in asked {
            let storage = self.storage_of("disks", source, disks, machines, at);
            for disk in disks.ready().into_iter().flatten() {
                let model = disk.model.clone().unwrap_or_default();
                let detail = match disk.temperature_celsius {
                    Some(celsius) if disk.temperature_high() => {
                        format!("{model} · {celsius:.0} °C")
                    }
                    _ => model,
                };
                let (health, known_until) = match (disk.health(), disk.old(now)) {
                    (Health::Down | Health::Degraded, Some(_)) => {
                        (Health::Unknown, disk.read_at.clone())
                    }
                    (health, _) => (health, None),
                };
                self.stored(
                    &storage,
                    &disk.machine,
                    &disk.device,
                    health,
                    detail.clone(),
                );
                if let Some(known_until) = known_until {
                    let title = format!("{} · {}", disk.machine, disk.device);
                    self.items.push(Attention {
                        kind: AttentionKind::Storage,
                        id: Known::stored(&title).id,
                        title,
                        detail,
                        module: Module::Storage,
                        source: Some(source.clone()),
                        known_until: Some(known_until),
                        ..Attention::default()
                    });
                }
            }
        }
    }

    /// The part of `source` that says how its storage is, read at `at`.
    fn storage_of<'s, T>(
        &mut self,
        part: &'s str,
        source: &'s str,
        section: &Section<T>,
        machines: &'s Asked<Vec<Machine>>,
        at: Instant,
    ) -> Storage<'s> {
        let machines: Vec<&Machine> = machines
            .iter()
            .filter(|(of, _)| of == source)
            .flat_map(|(_, machines)| machines.ready().into_iter().flatten())
            .collect();
        self.parts.push(Part {
            id: part_id(part, source),
            at,
            answered: section.ready().is_some(),
            up: machines
                .iter()
                .filter(|machine| machine.up)
                .map(|machine| machine.name.clone())
                .collect(),
        });
        Storage {
            part,
            source,
            listed: machines.iter().map(|one| one.name.as_str()).collect(),
        }
    }

    fn stored(
        &mut self,
        storage: &Storage<'_>,
        machine: &str,
        name: &str,
        health: Health,
        detail: String,
    ) {
        let title = format!("{machine} · {name}");
        let origin = Origin {
            part: part_id(storage.part, storage.source),
            apart: storage.part,
            outage_of: None,
        };
        match health {
            Health::Up => {}
            Health::Unknown => self.cannot_tell(AttentionKind::Storage, &title, origin),
            Health::Down | Health::Degraded => {
                self.add(
                    Attention {
                        kind: AttentionKind::Storage,
                        severity: health,
                        title,
                        detail,
                        module: Module::Storage,
                        suggestion: None,
                        source: Some(storage.source.to_string()),
                        ..Attention::default()
                    },
                    origin,
                );
                // An exporter of disks may name them by its own address,
                // which no machine of the list has: that one says nothing.
                if let (true, Some(found)) =
                    (storage.listed.contains(&machine), self.found.last_mut())
                {
                    found.machine = Some(machine.to_string());
                }
            }
        }
    }

    /// The workloads that are not running well: `suggestion` for those whose
    /// source said why.
    pub fn workloads(
        &mut self,
        unhealthy: Vec<Unhealthy>,
        parts: Vec<(String, bool)>,
        at: Instant,
    ) {
        for (source, answered) in parts {
            self.part(part_id("workloads", &source), at, answered);
        }
        for one in unhealthy {
            let Unhealthy {
                source,
                severity,
                title,
                suggestion,
            } = one;
            let origin = Origin {
                part: part_id("workloads", &source),
                apart: "",
                outage_of: None,
            };
            match suggestion {
                Some(suggestion) => self.add(
                    Attention {
                        kind: AttentionKind::Workload,
                        severity,
                        title,
                        detail: suggestion.action.english().to_string(),
                        module: Module::Infra,
                        suggestion: Some(suggestion),
                        source: Some(source),
                        ..Attention::default()
                    },
                    origin,
                ),
                None => self.cannot_tell(AttentionKind::Workload, &title, origin),
            }
        }
    }

    /// The applications that are to ask for this server's sign-in and can
    /// be reached without it (ADR 85). One whose state is not known keeps
    /// what was told of it; without a source of routes nothing is said.
    pub fn sign_ins(&mut self, entries: &[SignIn], sources: usize, at: Instant) {
        if sources == 0 {
            return;
        }
        let part = part_id("sign_in", "routes");
        self.part(part.clone(), at, true);
        for entry in entries.iter().filter(|entry| entry.to_act_on) {
            let origin = Origin {
                part: part.clone(),
                apart: entry.host.as_deref().unwrap_or(&entry.id),
                outage_of: None,
            };
            match (entry.state, &entry.address) {
                (SignInState::Beside, Some(address)) => self.add(
                    Attention {
                        kind: AttentionKind::SignIn,
                        severity: Health::Degraded,
                        title: entry.name.clone(),
                        // The address: nothing to translate.
                        detail: address.clone(),
                        module: Module::Security,
                        suggestion: None,
                        source: match &entry.of {
                            Of::Service(id) => Some(id.clone()),
                            _ => None,
                        },
                        ..Attention::default()
                    },
                    origin,
                ),
                (SignInState::Required, _) => {}
                _ => self.cannot_tell(AttentionKind::SignIn, &entry.name, origin),
            }
        }
    }

    /// The certificates that ended or end within [`ENDS_SOON`] with nothing
    /// that renews them in time.
    pub fn certificates(&mut self, certificates: &Certificates, now: u64, at: Instant) {
        for issuer in &certificates.sources {
            let part = part_id("certificates", &issuer.id);
            self.part(part.clone(), at, issuer.view.ready().is_some());
            for issued in issuer.view.ready().iter().flat_map(|view| &view.issued) {
                let title = match &issued.scope {
                    Some(scope) => format!("{scope}/{}", issued.name),
                    None => issued.name.clone(),
                };
                let origin = Origin {
                    part: part.clone(),
                    apart: &issued.issuer,
                    outage_of: None,
                };
                let Some(end) = issued.not_after else {
                    self.cannot_tell(AttentionKind::Certificate, &title, origin);
                    continue;
                };
                let Some(severity) = ends(issued, end, now) else {
                    continue;
                };
                // The names and the day it ends: nothing to translate.
                let day = time::rfc3339(end).chars().take(10).collect::<String>();
                let detail = match issued.hosts.as_slice() {
                    [] => day,
                    hosts => format!("{} · {day}", hosts.join(", ")),
                };
                self.add(
                    Attention {
                        kind: AttentionKind::Certificate,
                        severity,
                        title,
                        detail,
                        module: Module::Security,
                        suggestion: None,
                        source: Some(issuer.id.clone()),
                        ..Attention::default()
                    },
                    origin,
                );
            }
        }
    }
}

/// The name of the condition `alert` of `source` is: one name fires for many
/// things, and its labels say which.
pub(crate) fn alert_key(alert: &Alert, source: &str) -> String {
    let labels: Vec<String> = alert
        .labels
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    let part = part_id("alerts", source);
    key(AttentionKind::Alert, &alert.name, &part, &labels.join("\0"))
}

/// An alert as an item: called by what stopped, and by its own name when
/// nobody knows what that is.
fn alert_item(alert: &Alert, source: &str) -> Attention {
    let named = alert
        .about
        .as_ref()
        .is_some_and(|about| *about != alert.name);
    Attention {
        kind: AttentionKind::Alert,
        severity: match alert.severity.as_str() {
            "critical" | "error" => Health::Down,
            _ => Health::Degraded,
        },
        title: alert.about.clone().unwrap_or_else(|| alert.name.clone()),
        detail: alert.summary.clone(),
        module: Module::Monitoring,
        source: Some(source.to_string()),
        id: alert.id.clone(),
        since: Some(alert.since.clone()).filter(|since| time::unix(since).is_some()),
        told_by: named.then(|| alert.name.clone()).into_iter().collect(),
        ..Attention::default()
    }
}

/// How bad the end of a certificate is; `None` while it is in order. One
/// whose renewal is planned and not late is, however close its end.
fn ends(issued: &Issued, end: u64, now: u64) -> Option<Health> {
    match issued.state(now) {
        IssuedState::Expired => Some(Health::Down),
        IssuedState::Fine | IssuedState::NotKnown => None,
        _ => (end <= now.saturating_add(ENDS_SOON)).then_some(Health::Degraded),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_condition_has_a_name_of_its_own_and_keeps_it() {
        let disk = |title, source| key(AttentionKind::Storage, title, source, "disks");
        let one = disk("nas · sdb", "metrics");
        assert!(one.starts_with("storage-nas-sdb-"), "{one}");
        assert_eq!(one, disk("nas · sdb", "metrics"));
        assert_ne!(one, disk("nas · sdb", "other"));
        assert_ne!(
            one,
            disk("nas - sdb", "metrics"),
            "the same slug, not the same disk"
        );
        assert!(disk("データ", "metrics").starts_with("storage-"));
        assert!(!one.contains(['/', '.', ' ']));
    }

    #[test]
    fn a_certificate_needs_attention_only_when_nothing_renews_it_in_time() {
        let day = 86_400;
        let now = 1_000 * day;
        let issued = |end: u64, renew_at: Option<u64>| Issued {
            name: "wiki".into(),
            scope: Some("web".into()),
            hosts: vec!["wiki.example.org".into()],
            issuer: "house".into(),
            not_after: Some(end),
            renew_at,
            ready: None,
        };
        let sources = |list: Vec<Issued>| Certificates {
            sources: vec![paapeos_core::exposure::IssuerSource {
                id: "issuer".into(),
                name: "Issuer".into(),
                view: Section::Ready(paapeos_core::exposure::certs::IssuerView {
                    issuers: Vec::new(),
                    issued: list,
                }),
            }],
            ..Certificates::default()
        };
        let seen = |one: Issued| {
            let mut list = List::new(&[]);
            list.certificates(&sources(vec![one]), now, Instant::now());
            list.items.pop()
        };
        assert_eq!(seen(issued(now + 30 * day, None)), None);
        assert_eq!(seen(issued(now + 3 * day, Some(now + day))), None);
        let soon = seen(issued(now + 3 * day, None)).unwrap();
        assert_eq!(soon.kind, AttentionKind::Certificate);
        assert_eq!(soon.severity, Health::Degraded);
        assert_eq!(soon.title, "web/wiki");
        assert_eq!(soon.source.as_deref(), Some("issuer"));
        assert!(
            soon.detail.starts_with("wiki.example.org · 19"),
            "{}",
            soon.detail
        );
        let late = seen(issued(now + 3 * day, Some(now - day))).unwrap();
        assert_eq!(late.severity, Health::Degraded);
        let ended = seen(issued(now - day, None)).unwrap();
        assert_eq!(ended.severity, Health::Down);
    }
}
