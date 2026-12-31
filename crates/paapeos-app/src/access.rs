//! The service as one caller may see it (ADR 49).
//!
//! The rule is [`paapeos_core::access`]. It is not asked at each place that
//! shows or operates something: that list grows, and one place forgotten is
//! a leak. Instead [`Service::viewed`] builds a second [`Service`] that was
//! never given what the caller may not reach: its providers, its registry,
//! its apps and its agents are cut, and every use case over it, also one
//! written later, answers for a hidden service as for one that does not
//! exist.
//!
//! What somebody may reach is a [`Visible`]. Two callers with an equal one
//! see the same, so they share one view and what it has read.
//!
//! Events are not cut by a view: they are published once, and a stream of
//! them outlives the rules it was opened under. See
//! [`events::Readers`](crate::events::Readers).
//!
//! A view cuts what a service gives. It cannot cut what *another* service
//! says about it: an alert, a workload or a machine may carry the name of a
//! service the reader does not see (`docs/explanation/security.md`). A host
//! that is said as one is left out (`Service::withholds_host`).

use crate::apps::Apps;
use crate::settings::CHANGE_ACTION;
use crate::{Cached, Caches, Providers, Service, DNS_TTL, PROBE_TTL};
use futures::future::BoxFuture;
use paapeos_core::access::{link_slug, AccessPolicy, Grant, Level, Resource, Rule, Subject};
use paapeos_core::config::{agent_workload, Actions, AgentEntry, AppEntry, Config};
use paapeos_core::credentials::ActorKind;
use paapeos_core::exposure::reach::host_of;
use paapeos_core::model::{Audience, AuditEvent, AuditFilter, Principal, Role};
use paapeos_core::network::Source;
use paapeos_core::people::Asker;
use paapeos_core::ports::Sourced;
use paapeos_core::service::{modules_of, Capability, ServiceInfo, ServiceStatus};
use paapeos_core::settings::{access_key, names_people, service_key, Change, LeftOut, Version};
use paapeos_core::Section;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Whether who reads `capability` is decided by its own section or its own
/// person (ADR 25, 26, 29, 31, 36, 37) and not by the role alone: a member
/// reaches it without any rule here, exactly as far as those say.
fn has_readers_of_its_own(capability: Capability) -> bool {
    Capability::PERSONAL.contains(&capability)
        || matches!(
            capability,
            Capability::Home
                | Capability::Games
                | Capability::GamingComputers
                | Capability::Consoles
                | Capability::Projects
                | Capability::Messages
                | Capability::Photos
                | Capability::Files
        )
}

/// Whether somebody may act on one service, and what says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// They may: a rule grants it, or none names the service for them and
    /// their role acts.
    Allowed,
    /// No rule lets them, and neither does their role. Also said of a
    /// service hidden from them, as of one that was never there.
    ByRole,
    /// They know the service, and the rule that shows it to them does not
    /// grant its actions, whatever their role.
    ByRule,
    /// Their role acts, but this service is hidden from them: it is for the
    /// use case to answer that there is none.
    Hidden,
}

/// Why somebody a rule grants less than `operate` on the service `id` does
/// not act on it.
pub(crate) fn only_shown(id: &str) -> String {
    format!(
        "you are granted to see \"{}\", not to act on it",
        id.escape_default()
    )
}

/// What one caller is granted of this server's services and links, holding
/// only what differs from "everything": equal for callers who see the same.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Visible {
    /// Services granted something else than what no rule gives.
    services: BTreeMap<String, Grant>,
    /// Links, by slug: `None` hidden, `Discover` by name only, `Open`.
    links: BTreeMap<String, Level>,
    /// Installed apps with a rule, by id: `None` hidden. One with no rule
    /// is decided by its audience (ADR 22).
    apps: BTreeMap<String, Level>,
    /// What no rule names is not theirs (a member), but for what has
    /// readers of its own.
    ruled_only: bool,
}

impl Visible {
    pub(crate) fn new(policy: &AccessPolicy, subject: &Subject) -> Visible {
        // No resource has an empty id, so no rule: what the role alone gives.
        let by_role = policy.level(subject, &Resource::Service(""));
        let ruled_only = by_role.is_none();
        let mut out = Visible {
            ruled_only,
            ..Visible::default()
        };
        if policy.is_empty() {
            return out;
        }
        // The rules of services that are not running count too: a service
        // taken out for a while is still named in the settings.
        for id in policy.services.keys() {
            let mut grant = policy
                .grant(subject, &Resource::Service(id))
                .unwrap_or_else(|| Grant::whole(Level::None));
            grant.only.sort_unstable_by_key(|one| one.slug());
            grant.only.dedup();
            // Kept also when it is more than the role gives: a use case may
            // ask what a rule gave (`granted_to_act`).
            if by_role != Some(Level::Operate) || grant != Grant::whole(Level::Operate) {
                out.services.insert(id.clone(), grant);
            }
        }
        for slug in policy.links.keys() {
            // A slug is the slug of itself, so it finds its own rule.
            let level = policy
                .level(subject, &Resource::Link(slug))
                .unwrap_or(Level::None)
                .min(Level::Open);
            if ruled_only || level != Level::Open {
                out.links.insert(slug.clone(), level);
            }
        }
        for id in policy.apps.keys() {
            // Its rule decides, so the audience given here is not asked.
            let level = policy
                .level(subject, &Resource::App(id, Audience::Viewer))
                .unwrap_or(Level::None);
            if by_role != Some(Level::Operate) || level != Level::Operate {
                out.apps.insert(id.clone(), level);
            }
        }
        out
    }

    /// What somebody of whom only a name is known, or not even that, sees:
    /// of what has a rule, only what it grants that very name. What the
    /// household is granted is not theirs, since nothing says they are
    /// still of it.
    pub(crate) fn of_a_stranger(policy: &AccessPolicy, name: Option<&str>) -> Visible {
        let who = Principal {
            name: name.unwrap_or_default().to_string(),
            role: Role::Viewer,
        };
        let named = |rule: &Rule| name.is_some_and(|name| rule.people.contains_key(name));
        let mut out = Visible::new(policy, &Subject::person(&who));
        for (id, _) in policy.services.iter().filter(|(_, rule)| !named(rule)) {
            out.services.insert(id.clone(), Grant::whole(Level::None));
        }
        for (id, _) in policy.apps.iter().filter(|(_, rule)| !named(rule)) {
            out.apps.insert(id.clone(), Level::None);
        }
        for (slug, _) in policy.links.iter().filter(|(_, rule)| !named(rule)) {
            out.links.insert(slug.clone(), Level::None);
        }
        out
    }

    /// Whether something is kept from this caller. One who is granted more
    /// than their role gives is not [whole](Self::is_whole), and nothing is
    /// kept from them.
    #[must_use]
    pub fn hides(&self) -> bool {
        self.ruled_only
            || self
                .services
                .values()
                .any(|grant| !grant.only.is_empty() || !grant.allows(Level::Read, None))
            || self.links.values().any(|level| *level < Level::Open)
            || self.apps.values().any(|level| *level < Level::Read)
    }

    /// How far a rule lets them get with the installed app `id`; `None`
    /// when no rule says it, and then its audience does.
    pub(crate) fn app(&self, id: &str) -> Option<Level> {
        self.apps.get(id).copied()
    }

    /// How far they get with the site of the installed app `id` (ADR 85): the
    /// sign-in in front of it knows no audience, and lets nobody in whom
    /// neither a rule nor the role does.
    pub(crate) fn site_of(&self, id: &str) -> Level {
        let without = if self.ruled_only {
            Level::None
        } else {
            Level::Open
        };
        self.app(id).unwrap_or(without)
    }

    /// Whether a rule says anything of installed apps here.
    pub(crate) fn rules_apps(&self) -> bool {
        !self.apps.is_empty()
    }

    /// Whether nothing is cut: this caller is served by the whole service.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        *self == Visible::default()
    }

    /// Whether they get as far as `level` with the service `id`: for
    /// `capability` when that is one capability's data or action, for the
    /// service itself (its name, its address, its settings) when `None`.
    #[must_use]
    pub fn allows(&self, id: &str, capability: Option<Capability>, level: Level) -> bool {
        match self.services.get(id) {
            Some(grant) => grant.allows(level, capability),
            None if self.ruled_only => capability.is_some_and(has_readers_of_its_own),
            None => true,
        }
    }

    /// How far they get with the link `name`.
    fn link(&self, name: &str) -> Level {
        match self.links.get(&link_slug(name)) {
            Some(level) => *level,
            None if self.ruled_only => Level::None,
            None => Level::Open,
        }
    }

    /// `services` as they see them: without the hidden ones, and without the
    /// address of those they only know are there.
    fn registry(&self, services: &[ServiceInfo]) -> Vec<ServiceInfo> {
        services
            .iter()
            .filter(|service| self.allows(&service.id, None, Level::Discover))
            .map(|service| {
                let mut service = service.clone();
                if !self.allows(&service.id, None, Level::Open) {
                    service.url = None;
                    service.health_url = None;
                    service.runs_on = None;
                }
                let id = &service.id;
                service
                    .capabilities
                    .retain(|one| self.allows(id, Some(*one), Level::Read));
                service.modules = modules_of(&service.capabilities);
                service
            })
            .collect()
    }

    /// The providers they may read, and the write ports they may operate.
    /// Every field is written out: a list added later does not compile
    /// until somebody says here whose it is.
    fn providers(&self, all: &Providers) -> Providers {
        use Capability as C;
        let sourced = Cut(self);
        Providers {
            machines: sourced.read(&all.machines, C::Machines),
            alerts: sourced.read(&all.alerts, C::Alerts),
            checks: sourced.read(&all.checks, C::Checks),
            cluster: sourced.read(&all.cluster, C::Cluster),
            control: sourced.to(&all.control, C::Cluster, Level::Operate),
            diagnostics: sourced.read(&all.diagnostics, C::Cluster),
            volumes: sourced.read(&all.volumes, C::Volumes),
            models: sourced.read(&all.models, C::Models),
            vault: sourced.one(all.vault.as_ref(), C::Vault),
            code: sourced.read(&all.code, C::Code),
            media: sourced.read(&all.media, C::Media),
            downloads: sourced.read(&all.downloads, C::Downloads),
            wanted: sourced.read(&all.wanted, C::Wanted),
            requests: sourced.read(&all.requests, C::Requests),
            indexers: sourced.read(&all.indexers, C::Indexers),
            subtitles: sourced.read(&all.subtitles, C::Subtitles),
            bandwidth: sourced.read(&all.bandwidth, C::Bandwidth),
            speed_tests: sourced.read(&all.speed_tests, C::SpeedTests),
            finance: sourced.read(&all.finance, C::Finance),
            fitness: sourced.read(&all.fitness, C::Fitness),
            reading: sourced.read(&all.reading, C::Reading),
            news: sourced.read(&all.news, C::News),
            home: sourced.one(all.home.as_ref(), C::Home),
            inboxes: sourced.read(&all.inboxes, C::Messages),
            games: sourced.read(&all.games, C::Games),
            gaming: sourced.read(&all.gaming, C::GamingComputers),
            converters: sourced.read(&all.converters, C::Consoles),
            projects: sourced.read(&all.projects, C::Projects),
            photos: sourced.by(&all.photos, C::Photos, |one| &one.service),
            images: sourced.by(&all.images, C::Images, |one| &one.service),
            files: sourced.by(&all.files, C::Files, |one| &one.service),
            filters: sourced.network(&all.filters, C::DnsFilter, Level::Read),
            access: sourced.network(&all.access, C::Access, Level::Read),
            firewalls: sourced.network(&all.firewalls, C::Firewall, Level::Read),
            issuers: sourced.network(&all.issuers, C::Certificates, Level::Read),
            renewers: sourced.network(&all.renewers, C::Certificates, Level::Operate),
            routes: sourced.network(&all.routes, C::Routes, Level::Read),
            enforcers: sourced.network(&all.enforcers, C::Cluster, Level::Operate),
            packages: sourced.network(&all.packages, C::Packages, Level::Read),
            // paapeOS's own, of no service.
            prober: all.prober.clone(),
            dns: all.dns.clone(),
            network_prober: all.network_prober.clone(),
            speedtest_executor: all.speedtest_executor.clone(),
        }
    }
}

/// The lists of [`Providers`], cut to a [`Visible`].
struct Cut<'a>(&'a Visible);

impl Cut<'_> {
    fn by<T: Clone>(&self, all: &[T], capability: Capability, id: fn(&T) -> &String) -> Vec<T> {
        all.iter()
            .filter(|one| self.0.allows(id(one), Some(capability), Level::Read))
            .cloned()
            .collect()
    }

    fn to<T: ?Sized>(
        &self,
        all: &[Sourced<T>],
        capability: Capability,
        level: Level,
    ) -> Vec<Sourced<T>> {
        all.iter()
            .filter(|one| self.0.allows(&one.source, Some(capability), level))
            .cloned()
            .collect()
    }

    fn read<T: ?Sized>(&self, all: &[Sourced<T>], capability: Capability) -> Vec<Sourced<T>> {
        self.to(all, capability, Level::Read)
    }

    fn one<T: ?Sized>(
        &self,
        one: Option<&Sourced<T>>,
        capability: Capability,
    ) -> Option<Sourced<T>> {
        one.filter(|one| self.0.allows(&one.source, Some(capability), Level::Read))
            .cloned()
    }

    fn network<T: ?Sized>(
        &self,
        all: &[Source<T>],
        capability: Capability,
        level: Level,
    ) -> Vec<Source<T>> {
        all.iter()
            .filter(|one| self.0.allows(&one.id, Some(capability), level))
            .cloned()
            .collect()
    }
}

/// What makes a [`Service`] a view of another one.
pub(crate) struct View {
    /// The whole service.
    root: Arc<Service>,
    visible: Visible,
    /// Apps shown by name and state alone, with the address only the probe
    /// uses.
    pub(crate) named: Vec<AppEntry>,
    /// The addresses not given to this caller.
    withheld: Vec<String>,
    /// The hosts at which a reverse proxy serves what they may not open (ADR
    /// 85), on any port.
    fronts: Vec<String>,
    /// The hosts that lead nowhere but to what they are not given: left out
    /// of what other services say by host.
    hosts: Vec<String>,
}

/// The host, port and path of `url`, to tell whether two lead to one place.
fn place(url: &str) -> (String, &str) {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    let usual = match scheme.to_ascii_lowercase().as_str() {
        "http" => ":80",
        "https" => ":443",
        _ => "",
    };
    let host = host.strip_suffix(usual).unwrap_or(&host).to_string();
    (host, path.trim_end_matches('/'))
}

/// Whether `a` and `b` are one address, or one is under the other.
fn overlap(a: &str, b: &str) -> bool {
    let ((host_a, a), (host_b, b)) = (place(a), place(b));
    let under = |path: &str, of: &str| {
        of.is_empty()
            || path
                .strip_prefix(of)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    host_a == host_b && (under(a, b) || under(b, a))
}

impl View {
    fn withholds(&self, url: &str) -> bool {
        let host = host_of(url);
        let host = host.as_deref().map(|host| host.trim_end_matches('.'));
        self.withheld.iter().any(|kept| overlap(kept, url))
            || self.fronts.iter().any(|kept| host == Some(kept.as_str()))
    }
}

/// The first word of a setting's key: `access` of `access.services.films`.
fn family(key: &str) -> &str {
    key.split('.').next().unwrap_or(key)
}

/// Whether `asker` administers the server, and with it what they may not see
/// (ADR 49): an operator, in person or with a client they use. An agent or an
/// app that changes settings does not.
fn administers(asker: &Asker) -> bool {
    asker.principal().is_some_and(|who| who.role.may_act())
        && matches!(asker.kind, Some(ActorKind::Person | ActorKind::Client))
}

impl Service {
    /// The rules of `[access]`. Without them the role decides.
    #[must_use]
    pub fn with_access(mut self, access: AccessPolicy) -> Service {
        self.access = Arc::new(access);
        self
    }

    /// The rules that name the service `id` or the person `name`, by their
    /// keys: the ones that say what that person has of that service.
    #[must_use]
    pub fn rules_naming(&self, id: &str, name: &str) -> BTreeMap<String, Rule> {
        let access = &self.access;
        [
            ("services", &access.services),
            ("apps", &access.apps),
            ("links", &access.links),
            ("televisions", &access.televisions),
        ]
        .into_iter()
        .flat_map(|(kind, rules)| rules.iter().map(move |(about, rule)| (kind, about, rule)))
        .filter(|(kind, about, rule)| {
            (*kind == "services" && *about == id) || rule.people.contains_key(name)
        })
        .map(|(kind, about, rule)| (access_key(kind, about), rule.clone()))
        .collect()
    }

    /// What `subject` may see of this service.
    #[must_use]
    pub fn visible_to(&self, subject: &Subject) -> Visible {
        let whole = self.whole();
        Visible::new(&whole.access, subject)
    }

    /// Whether `subject` may open `resource`, by the rules in force: asked
    /// of the whole service, from memory.
    #[must_use]
    pub fn may_open(&self, subject: &Subject, resource: &Resource) -> bool {
        self.whole()
            .access
            .allows(subject, resource, None, Level::Open)
    }

    /// This service cut to `visible`: what is hidden was never given to it.
    /// It reads for itself, so what it keeps for a while is its own; the
    /// stores, the limits, the operations, the pool and everything else that
    /// writes are the ones of the whole service.
    #[must_use]
    pub fn viewed(self: &Arc<Self>, visible: &Visible) -> Service {
        let root = self.root();
        let mut withheld: Vec<String> = root
            .services
            .iter()
            .filter(|service| !visible.allows(&service.id, None, Level::Open))
            .filter_map(|service| service.url.clone())
            .collect();
        // The host a reverse proxy serves something at leads there as well.
        let closed = root.sign_in.apps.values().filter(|entry| {
            let opens = match entry.resource() {
                Some(Resource::Link(slug)) => visible.link(slug) >= Level::Open,
                Some(Resource::Service(id)) => visible.allows(id, None, Level::Open),
                Some(Resource::App(id, _)) => visible.site_of(id) >= Level::Open,
                _ => false,
            };
            !opens
        });
        let fronts = closed.map(|entry| entry.host.clone()).collect();
        let (mut open, mut named) = (Vec::new(), Vec::new());
        let mut plain = Vec::new();
        let site = |link: &AppEntry| link.place.and_then(|_| root.app_at(&link.url));
        for app in &root.declared_apps {
            let service = root.services.iter().find(|service| {
                service.name == app.name && service.url.as_deref() == Some(app.url.as_str())
            });
            let ruled = root.access.rule(&Resource::Link(&app.name)).is_some();
            let link = visible.link(&app.name);
            let level = match service {
                // A service listed among the apps is the service; a link of
                // the same name and address keeps its own rule.
                Some(service) => {
                    let of_service = [Level::Open, Level::Discover]
                        .into_iter()
                        .find(|level| visible.allows(&service.id, None, *level))
                        .unwrap_or(Level::None);
                    if ruled {
                        of_service.min(link)
                    } else {
                        of_service
                    }
                }
                // Its own rule cannot open the site of an app that refuses them.
                None if ruled => site(app).map_or(link, |id| link.min(visible.site_of(id))),
                // A link that is the site of an installed app is the app: the
                // rule that lets somebody in there says who is told of it.
                None => match site(app).and_then(|id| visible.app(id)) {
                    Some(of_app) => of_app,
                    // Without a rule, a link to what is hidden is hidden.
                    None => {
                        plain.push(app.clone());
                        continue;
                    }
                },
            };
            match level {
                Level::None => withheld.push(app.url.clone()),
                Level::Discover => {
                    withheld.push(app.url.clone());
                    named.push(app.clone());
                }
                _ => open.push(app.clone()),
            }
        }
        let mut view = View {
            root: root.clone(),
            visible: visible.clone(),
            named,
            withheld,
            fronts,
            hosts: Vec::new(),
        };
        if visible.ruled_only {
            view.withheld.extend(plain.into_iter().map(|app| app.url));
        } else {
            open.extend(plain.into_iter().filter(|app| !view.withholds(&app.url)));
            // In the order they were declared, as without a rule.
            open.sort_by_key(|app| root.declared_apps.iter().position(|one| one == app));
        }
        view.hosts = {
            let services = root.services.iter();
            let given: Vec<String> = services
                .filter(|service| visible.allows(&service.id, None, Level::Open))
                .filter_map(|service| service.url.as_deref())
                .chain(open.iter().map(|app| app.url.as_str()))
                .filter_map(host_of)
                .collect();
            // Of an address below a host, the host says nothing.
            let own = view.withheld.iter().filter_map(|url| {
                let (host, path) = place(url);
                path.is_empty().then_some(host)
            });
            own.chain(view.fronts.iter().cloned())
                .filter(|host| !given.contains(host))
                .collect()
        };
        let agent = |agent: &&AgentEntry| {
            let source = agent.workload.as_deref().and_then(agent_workload);
            !visible.ruled_only
                && !agent.url.as_deref().is_some_and(|url| view.withholds(url))
                && !matches!(source, Some((Some(source), _, _))
                    if !visible.allows(source, Some(Capability::Cluster), Level::Read))
        };
        let declared_agents = root.declared_agents.iter().filter(agent).cloned().collect();
        let mut actions: Actions = root.actions.clone();
        actions
            .allowed_scopes
            .retain(|id, _| visible.allows(id, Some(Capability::Cluster), Level::Operate));
        // As in `providers`, every field on purpose.
        Service {
            providers: visible.providers(&root.providers),
            pictures: root.pictures.clone(),
            wanted: root.wanted.clone(),
            services: visible.registry(&root.services),
            declared_apps: open,
            inventory: root.inventory.clone(),
            declared_agents,
            actions,
            language: root.language,
            access: root.access.clone(),
            audit_log: root.audit_log.clone(),
            media_request_sessions: root.media_request_sessions.clone(),
            watches: root.watches.clone(),
            watch_wait: root.watch_wait,
            opens: root.opens.clone(),
            health_history: root.health_history.clone(),
            measures: root.measures.clone(),
            retention: root.retention,
            network: root.network.clone(),
            networking: root.networking.clone(),
            state_store: root.state_store.clone(),
            speedtest_handle: root.speedtest_handle.clone(),
            limit: root.limit,
            apps_cache: Cached::new(PROBE_TTL),
            agents_cache: Cached::new(PROBE_TTL),
            dns_cache: Cached::new(DNS_TTL),
            services_cache: Cached::new(PROBE_TTL),
            caches: Caches::new(),
            pool: root.pool.clone(),
            comms: root.comms.clone(),
            action_limit: root.action_limit,
            throttle: root.throttle.clone(),
            operations: root.operations.clone(),
            follow: root.follow,
            wakes: root.wakes.clone(),
            converters: root.converters.clone(),
            sends: root.sends.clone(),
            played: root.played.clone(),
            subtitle_asks: root.subtitle_asks.clone(),
            apps: root.apps.as_ref().map(|apps| {
                if visible.rules_apps() {
                    Arc::new(apps.viewed(visible))
                } else {
                    apps.clone()
                }
            }),
            notifier: root.notifier.clone(),
            report_writes: root.report_writes.clone(),
            events: root.events.clone(),
            shell: root.shell.clone(),
            // Only the whole service samples health.
            confirm: root.confirm.clone(),
            alerts: root.alerts.clone(),
            sectors: root.sectors.clone(),
            on_purpose: root.on_purpose.clone(),
            home: root.home.for_a_view(),
            study: root.study.clone(),
            studio: root.studio.clone(),
            updates: root.updates.clone(),
            programs: root.programs.clone(),
            detector: root.detector.clone(),
            sections: root.sections.clone(),
            settings: root.settings.clone(),
            people: root.people.clone(),
            interface: root.interface.clone(),
            certificates: root.certificates.clone(),
            security: root.security.for_a_view(),
            sign_in: root.sign_in.for_a_view(),
            files_part: root.files_part.clone(),
            view: Some(view),
        }
    }

    /// The whole service: the one a view was cut from, or this one.
    #[must_use]
    pub fn root(self: &Arc<Self>) -> Arc<Service> {
        match &self.view {
            Some(view) => view.root.clone(),
            None => self.clone(),
        }
    }

    /// Whether this service was cut for its caller.
    pub(crate) fn is_a_view(&self) -> bool {
        self.view.is_some()
    }

    pub(crate) fn whole(&self) -> &Service {
        self.view.as_ref().map_or(self, |view| &view.root)
    }

    /// Whether this service was not cut for its caller, or lets them get as
    /// far as `level` with the service `id`. See [`Visible::allows`].
    #[must_use]
    pub fn grants(&self, id: &str, capability: Option<Capability>, level: Level) -> bool {
        self.view
            .as_ref()
            .is_none_or(|view| view.visible.allows(id, capability, level))
    }

    /// Whether no rule keeps this caller from getting as far as `level` with
    /// the installed app `id`. Without a rule its audience decides besides.
    pub(crate) fn grants_app(&self, id: &str, level: Level) -> bool {
        self.view
            .as_ref()
            .and_then(|view| view.visible.app(id))
            .is_none_or(|granted| granted >= level)
    }

    /// Whether the sign-in in front of the site of the installed app `id`
    /// lets this caller in.
    pub(crate) fn opens_site(&self, id: &str) -> bool {
        self.reaches_site(id) >= Level::Open
    }

    /// How far this caller gets with that site.
    pub(crate) fn reaches_site(&self, id: &str) -> Level {
        let visible = self.view.as_ref().map(|view| &view.visible);
        visible.map_or(Level::Operate, |visible| visible.site_of(id))
    }

    /// Whether a rule itself grants this caller the actions of `capability`
    /// on the service `id`: for an action open also to whom the role does
    /// not let act. `false` without a rule, where [`grants`](Self::grants)
    /// says `true` because nothing is cut.
    #[must_use]
    pub fn granted_to_act(&self, id: &str, capability: Capability) -> bool {
        self.view
            .as_ref()
            .and_then(|view| view.visible.services.get(id))
            .is_some_and(|grant| grant.allows(Level::Operate, Some(capability)))
    }

    /// Whether `actor`, whose view this is, may carry out the actions of
    /// `capability` on the service `id`: a rule that names the service for
    /// them decides, `operate` allowing and less refusing whatever their
    /// role; without one the role does. With no `capability` the action is
    /// on the service itself, which a grant of only some of its capabilities
    /// does not give.
    #[must_use]
    pub fn may_act_on(
        &self,
        actor: &Principal,
        id: &str,
        capability: Option<Capability>,
    ) -> Decision {
        let rule = self
            .view
            .as_ref()
            .and_then(|view| view.visible.services.get(id));
        if let Some(grant) = rule {
            let whole = capability.is_some() || grant.only.is_empty();
            if whole && grant.allows(Level::Operate, capability) {
                return Decision::Allowed;
            }
            let shown = match capability {
                Some(_) => grant.allows(Level::Read, capability),
                None => grant.allows(Level::Discover, None),
            };
            if shown {
                return Decision::ByRule;
            }
        }
        match (actor.role.may_act(), rule) {
            (false, _) => Decision::ByRole,
            (true, Some(_)) => Decision::Hidden,
            (true, None) => Decision::Allowed,
        }
    }

    /// Whether `who`, a person this need not be the view of, may carry out
    /// the actions of `capability` on the service `id`.
    pub(crate) fn person_operates(
        &self,
        who: &Principal,
        id: &str,
        capability: Capability,
    ) -> bool {
        let theirs = Visible::new(&self.whole().access, &Subject::person(who));
        match theirs.services.get(id) {
            Some(grant) => grant.allows(Level::Operate, Some(capability)),
            None => who.role.may_act(),
        }
    }

    /// Whether the actions of `capability` on the service `id` are granted.
    /// The role an action asks for is asked besides.
    pub(crate) fn operates(&self, id: &str, capability: Capability) -> bool {
        self.grants(id, Some(capability), Level::Operate)
    }

    /// Whether `url` is an address this caller is not given.
    pub(crate) fn withholds(&self, url: &str) -> bool {
        self.view.as_ref().is_some_and(|view| view.withholds(url))
    }

    /// Whether `host`, as another service names it, leads only to what this
    /// caller is not given.
    pub(crate) fn withholds_host(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.');
        self.view.as_ref().is_some_and(|view| {
            let mut kept = view.hosts.iter();
            kept.any(|kept| kept.eq_ignore_ascii_case(host))
        })
    }

    /// Takes out of `hosts` the ones this caller is not told; `false` when
    /// there were some and none is left, so that nothing is to be said of
    /// what answers for them.
    pub(crate) fn tells_hosts(&self, hosts: &mut Vec<String>) -> bool {
        let none = hosts.is_empty();
        hosts.retain(|host| !self.withholds_host(host));
        none || !hosts.is_empty()
    }

    /// Whether this caller has only what a rule gives them, as a member.
    pub(crate) fn sees_ruled_only(&self) -> bool {
        let view = self.view.as_ref();
        view.is_some_and(|view| view.visible.ruled_only)
    }

    /// Whether some service that runs workloads is not shown here: a
    /// workload that is not found may then be one of its own.
    pub(crate) fn hides_workloads(&self) -> bool {
        self.providers.cluster.len() != self.whole().providers.cluster.len()
    }

    /// The registry of a view, with the health the whole service read, so
    /// that a view asks no service again; `None` when this is no view.
    pub(crate) fn viewed_statuses(&self) -> Option<BoxFuture<'_, Vec<ServiceStatus>>> {
        let root = &self.view.as_ref()?.root;
        Some(Box::pin(async move {
            let all = root.listed_services().await;
            self.services
                .iter()
                .filter_map(|service| {
                    let read = all.iter().find(|one| one.service.id == service.id)?;
                    Some(ServiceStatus {
                        service: service.clone(),
                        health: read.health,
                        found: Default::default(),
                        checked_at: read.checked_at.clone(),
                        on_purpose: false,
                    })
                })
                .collect()
        }))
    }

    /// `config` with only the services, apps and agents of this view, and
    /// without the rules, which name people.
    #[must_use]
    pub fn viewed_config(&self, config: &Config) -> Config {
        let mut config = config.clone();
        if self.view.is_some() {
            config
                .services
                .retain(|service| self.grants(&service.id, None, Level::Open));
            config.apps.retain(|app| {
                self.declared_apps
                    .iter()
                    .any(|shown| shown.name == app.name && shown.url == app.url)
            });
            config.agents.clone_from(&self.declared_agents);
            config.access = AccessPolicy::default();
        }
        config
    }

    /// The service whose settings `asker` reads: the whole one for an
    /// operator, who administers also what they may not see (ADR 49), in
    /// person or with a client they use; this one for anybody else.
    #[must_use]
    pub fn administered_by(&self, asker: &Asker) -> &Service {
        if administers(asker) {
            self.whole()
        } else {
            self
        }
    }

    /// The installed apps as `asker` changes them: every one for who
    /// administers the server, and for anybody else those they see, so that
    /// one hidden from them answers as one that is not installed.
    #[must_use]
    pub fn apps_changed_by(&self, asker: &Asker) -> Option<Arc<Apps>> {
        let apps = self.administered_by(asker).installed_apps()?;
        Some(if administers(asker) {
            apps.clone()
        } else {
            Arc::new(apps.changing_what_is_seen())
        })
    }

    /// Whether what the setting `key` is about is there for this caller: a
    /// service, or the service, app or link of an access rule. Asked of who
    /// does not administer the server before a change: what is not there for
    /// them answers as an id nothing has.
    pub(crate) fn finds_setting(&self, key: &str) -> bool {
        let Some(view) = &self.view else {
            return true;
        };
        match key.strip_prefix("access.").unwrap_or(key).split_once('.') {
            Some(("services", id)) => self.grants(id, None, Level::Read),
            Some(("apps", id)) => self.grants_app(id, Level::Discover),
            Some(("links", slug)) => {
                let among =
                    |links: &[AppEntry]| links.iter().any(|one| link_slug(&one.name) == slug);
                view.visible.link(slug) > Level::None
                    && (!among(&view.root.declared_apps)
                        || among(&self.declared_apps)
                        || among(&view.named))
            }
            _ => true,
        }
    }

    /// The newest `limit` audited actions `filter` lets through, newest
    /// first, as `asker` may read them. The target of an action is free
    /// text that names services and apps, so who has any of them hidden
    /// reads only what they did themselves; an operator who administers
    /// the server reads the whole log. The text of a change of settings is
    /// told as [`tells_setting`](Self::tells_setting) says, and the address
    /// somebody signed in with to who reads the roster. That somebody ran
    /// a personal action of an app is read by such an operator and by them,
    /// and by nobody else.
    pub async fn audit_for(
        &self,
        asker: &Asker,
        filter: &AuditFilter,
        limit: usize,
    ) -> Section<Vec<AuditEvent>> {
        let service = self.administered_by(asker);
        let told = |event| service.told_event(asker, event);
        let personal = |event: &AuditEvent| {
            crate::apps::is_personal(event)
                && asker.principal().is_none_or(|who| who.name != event.actor)
        };
        let hides = service
            .view
            .as_ref()
            .is_some_and(|view| view.visible.hides());
        if !hides && administers(asker) {
            return service.audit_query(filter, limit, told).await;
        }
        if !hides {
            // Cut before it is counted, or fewer than `limit` would tell.
            let mut read = service
                .audit_query(filter, crate::audit::SCAN_MAX, told)
                .await;
            if let Section::Ready(events) = &mut read {
                events.retain(|event| !personal(event));
                events.truncate(limit);
            }
            return read;
        }
        let asked = filter.actor.as_deref().filter(|actor| !actor.is_empty());
        let own = asker.principal().map(|who| who.name.as_str());
        match own {
            Some(own) if asked.is_none_or(|asked| asked == own) => {
                let filter = AuditFilter {
                    actor: Some(own.to_string()),
                    ..filter.clone()
                };
                service.audit_query(&filter, limit, told).await
            }
            _ if self.audit_log.is_none() => Section::NotConfigured,
            _ => Section::Ready(Vec::new()),
        }
    }

    /// Whether the settings may name `key` to this caller: not a service
    /// they do not read, and, where anything is hidden from them, neither
    /// who the people are nor the rules.
    #[must_use]
    pub fn names_setting(&self, key: &str) -> bool {
        self.view.is_none()
            || match key.split_once('.') {
                Some(("services", id)) => self.grants(id, None, Level::Read),
                Some(("people" | "access", _)) => false,
                _ => true,
            }
    }

    /// Whether `asker`, whose service this is
    /// ([`administered_by`](Self::administered_by)), reads the setting `key`
    /// and its text while what it is about is there. Who the people are and
    /// the rules of access are for operators who are people (ADR 44, 49), and
    /// a service hidden from somebody is not named to them.
    fn reads_setting(&self, asker: &Asker, key: &str) -> bool {
        (asker.reads_roster() || !names_people(key)) && self.names_setting(key)
    }

    /// Whether what is kept of the settings (their history, their list, the
    /// audit log) names `key` to `asker`, whose service this is
    /// ([`administered_by`](Self::administered_by)). A service that is not
    /// there any more is named only to who administers the server: it may
    /// have been private, and its rule went with it.
    #[must_use]
    pub fn tells_setting(&self, asker: &Asker, key: &str) -> bool {
        let gone = |id: &str| self.whole().services.iter().all(|one| one.id != id);
        self.reads_setting(asker, key)
            && (administers(asker) || !key.strip_prefix("services.").is_some_and(gone))
    }

    /// `changes` that `asker` just made or tried, as they read them: of one
    /// they are not told, only the family of its key. A service they add or
    /// take out is theirs to read, though it is not there before or after.
    pub(crate) fn told_changes(&self, asker: &Asker, changes: Vec<Change>) -> Vec<Change> {
        let mut out: Vec<Change> = Vec::new();
        for change in changes {
            let change = if self.reads_setting(asker, &change.key) {
                change
            } else {
                Change {
                    key: family(&change.key).to_string(),
                    old: None,
                    new: None,
                }
            };
            if !out.contains(&change) {
                out.push(change);
            }
        }
        out
    }

    /// `event` as `asker` reads it. Who may not act reads what updates did
    /// without the address of a private index. A change of settings they are
    /// not told says who made it, when, and the family of its key: not its
    /// text, nor the reason given for it.
    fn told_event(&self, asker: &Asker, mut event: AuditEvent) -> AuditEvent {
        let acts = asker.principal().is_some_and(|who| who.role.may_act());
        if !acts && event.action.starts_with("updates.") {
            crate::updates::cut_event(&mut event);
        }
        if !asker.reads_roster() {
            crate::sso::cut_event(&mut event);
        }
        if event.action != CHANGE_ACTION {
            return event;
        }
        // One key with its values, or the keys of one save.
        let keys = match event.target.split_once(": ") {
            Some((key, _)) => vec![key],
            None => event.target.split(", ").collect(),
        };
        if keys.iter().all(|key| self.tells_setting(asker, key)) {
            return event;
        }
        let mut told: Vec<&str> = Vec::new();
        for key in keys {
            let key = if self.tells_setting(asker, key) {
                key
            } else {
                family(key)
            };
            if !told.contains(&key) {
                told.push(key);
            }
        }
        event.target = told.join(", ");
        event.reason = None;
        event
    }

    /// The settings `table`, without the services
    /// [`names_setting`](Self::names_setting) leaves out.
    #[must_use]
    pub fn cut_settings(&self, mut table: toml::Table) -> toml::Table {
        if self.view.is_some() {
            if let Some(services) = table
                .get_mut("services")
                .and_then(toml::Value::as_array_mut)
            {
                services.retain(|entry| {
                    entry
                        .get("id")
                        .and_then(toml::Value::as_str)
                        .is_some_and(|id| self.names_setting(&service_key(id)))
                });
            }
        }
        table
    }

    /// A saved version of the settings, with only the keys and the services
    /// that [`tells_setting`](Self::tells_setting) names to `asker`.
    #[must_use]
    pub fn cut_version(&self, asker: &Asker, mut version: Version) -> Version {
        version.keys.retain(|key| self.tells_setting(asker, key));
        version
            .overlay
            .services
            .retain(|id, _| self.tells_setting(asker, &service_key(id)));
        version
    }

    /// The saved settings that do not fit the file and that
    /// [`tells_setting`](Self::tells_setting) names to `asker`, and why.
    #[must_use]
    pub fn told_left_out(&self, asker: &Asker, all: Vec<LeftOut>) -> Vec<LeftOut> {
        all.into_iter()
            .filter(|one| self.tells_setting(asker, &one.key))
            .map(|one| LeftOut {
                why: self.cut_reason(Some(one.why)).unwrap_or_default(),
                key: one.key,
            })
            .collect()
    }

    /// Why the saved settings are not applied, unless it names a service
    /// this caller does not read.
    #[must_use]
    pub fn cut_reason(&self, reason: Option<String>) -> Option<String> {
        let hidden = |reason: &str| {
            let whole = self.whole();
            let ids = whole.services.iter().map(|service| &service.id);
            ids.chain(whole.access.services.keys())
                .any(|id| !self.names_setting(&service_key(id)) && reason.contains(id.as_str()))
        };
        reason.map(|reason| {
            if hidden(&reason) {
                "the saved changes do not fit the configuration".to_string()
            } else {
                reason
            }
        })
    }
}

#[cfg(test)]
mod tests;
