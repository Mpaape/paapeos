use super::*;
use paapeos_core::async_trait;
use paapeos_core::games::{GameLibrary, Library};
use paapeos_core::model::{Alert, Health, Principal, Role, WorkloadKind, WorkloadRef};
use paapeos_core::ports::{
    AlertProvider, AppProber, ProviderError, ProviderResult, WorkloadControl,
};
use paapeos_core::Section;
use std::time::Duration;

/// A service that answers everything with nothing.
struct Quiet;

#[async_trait]
impl AlertProvider for Quiet {
    async fn alerts(&self) -> ProviderResult<Vec<Alert>> {
        Ok(Vec::new())
    }
}

#[async_trait]
impl WorkloadControl for Quiet {
    async fn restart(&self, _: WorkloadKind, _: &WorkloadRef) -> ProviderResult<()> {
        Ok(())
    }
}

#[async_trait]
impl GameLibrary for Quiet {
    fn name(&self) -> String {
        "Games".into()
    }
    async fn library(&self) -> ProviderResult<Library> {
        Err(ProviderError::Unreachable("off".into()))
    }
}

#[async_trait]
impl AppProber for Quiet {
    async fn probe(&self, _: &str) -> Health {
        Health::Up
    }
}

fn info(id: &str, capabilities: &[Capability]) -> ServiceInfo {
    ServiceInfo {
        place: None,
        id: id.into(),
        name: format!("The {id}"),
        adapter: "web".into(),
        capabilities: capabilities.to_vec(),
        modules: modules_of(capabilities),
        url: Some(format!("https://{id}.example.org")),
        runs_on: Some("rack".into()),
        health_url: Some(format!("https://{id}.example.org/health")),
        url_is_page: true,
    }
}

fn link(name: &str, url: &str) -> AppEntry {
    AppEntry {
        place: None,
        name: name.into(),
        url: url.into(),
        category: "apps".into(),
    }
}

/// A lab whose rules are `rules`.
fn lab(rules: &str) -> Arc<Service> {
    let quiet = Arc::new(Quiet);
    let providers = Providers {
        alerts: vec![
            Sourced::new("alarm", quiet.clone()),
            Sourced::new("cluster", quiet.clone()),
        ],
        control: vec![Sourced::new("cluster", quiet.clone())],
        games: vec![Sourced::new("arcade", quiet.clone())],
        prober: Some(quiet),
        ..Providers::default()
    };
    let links = vec![
        link("Wiki", "https://wiki.example.org"),
        link("Alarm page", "https://alarm.example.org/ui"),
        link("The arcade", "https://arcade.example.org"),
    ];
    let services = vec![
        info("alarm", &[Capability::Alerts]),
        info("cluster", &[Capability::Alerts, Capability::Cluster]),
        info("arcade", &[Capability::Games]),
    ];
    let agents = ["alarm/x/bot", "x/helper"].map(|workload| AgentEntry {
        name: workload.into(),
        role: String::new(),
        url: None,
        workload: Some(workload.into()),
    });
    let actions = Actions {
        allowed_scopes: BTreeMap::from([("cluster".into(), vec!["web".into()])]),
        ..Actions::default()
    };
    Arc::new(
        Service::new(providers, links, Duration::from_secs(1))
            .with_services(services)
            .with_agents(agents.to_vec())
            .with_actions(actions)
            .with_access(toml::from_str(rules).unwrap()),
    )
}

fn who(name: &str, role: Role) -> Principal {
    Principal {
        name: name.into(),
        role,
    }
}

fn view(lab: &Arc<Service>, principal: &Principal) -> Arc<Service> {
    Arc::new(lab.viewed(&lab.visible_to(&Subject::person(principal))))
}

fn ids(service: &Service) -> Vec<&str> {
    service.services.iter().map(|one| one.id.as_str()).collect()
}

fn sources<T: ?Sized>(list: &[Sourced<T>]) -> Vec<&str> {
    list.iter().map(|one| one.source.as_str()).collect()
}

async fn apps(service: &Service) -> Vec<(String, String, Health)> {
    match service.apps().await {
        Section::Ready(apps) => apps
            .into_iter()
            .map(|app| (app.name, app.url, app.health))
            .collect(),
        _ => Vec::new(),
    }
}

#[test]
fn without_a_rule_nothing_is_cut_for_who_reads_the_lab() {
    let house = lab("");
    for role in [Role::Viewer, Role::Operator] {
        assert!(house
            .visible_to(&Subject::person(&who("ana", role)))
            .is_whole());
    }
    assert!(house.visible_to(&Subject::nobody()).is_whole());
    // A rule that gives somebody everything cuts nothing for them.
    let ruled = lab("[services.alarm]\npeople = { ana = \"operate\" }\n");
    let ana = who("ana", Role::Operator);
    assert!(ruled.visible_to(&Subject::person(&ana)).is_whole());
    // To a viewer it gives more than their role: that is not lost.
    let ana = view(&ruled, &who("ana", Role::Viewer));
    assert!(ana.granted_to_act("alarm", Capability::Alerts));
    assert!(!ana.granted_to_act("cluster", Capability::Alerts));
    assert!(!ruled.granted_to_act("alarm", Capability::Alerts));
    assert!(!ruled.visible_to(&Subject::nobody()).is_whole());
}

#[tokio::test]
async fn a_hidden_service_is_in_no_part_of_the_view() {
    let house = lab("[services.alarm]\npeople = { ana = \"operate\" }\n");
    let bo = view(&house, &who("bo", Role::Operator));
    assert_eq!(ids(&bo), ["cluster", "arcade"]);
    assert_eq!(sources(&bo.providers.alerts), ["cluster"]);
    // Neither is a link to its address, nor the agent it runs.
    let shown = apps(&bo).await;
    assert!(shown.iter().all(|(_, url, _)| !url.contains("alarm")));
    assert_eq!(shown.len(), 2);
    assert_eq!(bo.declared_agents.len(), 1);
    // As an id that was never there.
    assert!(bo.history("alarm", 1).await.is_none());
    assert_eq!(bo.services().await.len(), 2);
    // The rest is whole, with its actions.
    assert_eq!(sources(&bo.providers.control), ["cluster"]);
    assert!(Arc::ptr_eq(&bo.root(), &house));
    assert!(Arc::ptr_eq(&bo.throttle, &house.throttle));
    assert!(Arc::ptr_eq(&bo.operations, &house.operations));
}

#[test]
fn a_grant_goes_as_far_as_its_level_and_its_capabilities() {
    let house = lab("[services.cluster.people]\n\
         ana = \"operate\"\nbo = \"read\"\neva = { may = \"operate\", only = [\"alerts\"] }\n");
    let operator = |name| view(&house, &who(name, Role::Operator));
    let bo = operator("bo");
    assert_eq!(sources(&bo.providers.alerts), ["alarm", "cluster"]);
    assert!(bo.providers.control.is_empty());
    assert!(bo.actions.allowed_scopes.is_empty());
    assert!(!bo.operates("cluster", Capability::Cluster));
    assert!(bo.operates("alarm", Capability::Alerts));
    let eva = operator("eva");
    assert_eq!(sources(&eva.providers.alerts), ["alarm", "cluster"]);
    assert!(eva.providers.control.is_empty(), "only alerts");
    assert_eq!(eva.services[1].capabilities, [Capability::Alerts]);
    assert_eq!(eva.services[1].modules, modules_of(&[Capability::Alerts]));
    assert_eq!(sources(&operator("ana").providers.control), ["cluster"]);
}

#[tokio::test]
async fn who_only_knows_it_is_there_is_told_its_state_and_not_its_address() {
    let house = lab("[services.alarm]\nhousehold = \"discover\"\n\
         [links.wiki]\nhousehold = \"discover\"\n");
    let bo = view(&house, &who("bo", Role::Viewer));
    let alarm = bo
        .services()
        .await
        .into_iter()
        .find(|one| one.service.id == "alarm")
        .unwrap();
    assert_eq!(alarm.health, Health::Up);
    assert_eq!((alarm.service.url, alarm.service.runs_on), (None, None));
    assert!(alarm.service.capabilities.is_empty());
    assert_eq!(sources(&bo.providers.alerts), ["cluster"]);
    let shown = apps(&bo).await;
    assert!(shown.contains(&("Wiki".into(), String::new(), Health::Up)));
    assert!(shown.iter().all(|(name, _, _)| name != "Alarm page"));
}

#[tokio::test]
async fn a_link_has_its_own_rule() {
    let house = lab("[services.alarm]\n\
         [links.wiki]\npeople = { ana = \"open\" }\n\
         [links.alarm-page]\nhousehold = \"open\"\n\
         [links.the-arcade]\n");
    let names = |shown: Vec<(String, String, Health)>| -> Vec<String> {
        shown.into_iter().map(|(name, _, _)| name).collect()
    };
    // Granted by name, though it leads to a hidden service; a link that
    // reads as a service of the same address is held to both rules.
    let ana = view(&house, &who("ana", Role::Viewer));
    assert_eq!(names(apps(&ana).await), ["Wiki", "Alarm page"]);
    let bo = view(&house, &who("bo", Role::Viewer));
    assert_eq!(names(apps(&bo).await), ["Alarm page"]);
    // What is left keeps the order it was declared in, ruled or not.
    let house = lab("[services.cluster]\n[links.the-arcade]\nhousehold = \"open\"\n");
    let bo = view(&house, &who("bo", Role::Viewer));
    let all = ["Wiki", "Alarm page", "The arcade"];
    assert_eq!(names(apps(&bo).await), all);
}

#[tokio::test]
async fn a_member_has_what_a_rule_grants_and_what_has_its_own_readers() {
    let house = lab("[services.alarm]\npeople = { kid = \"read\" }\n\
         [links.wiki]\nhousehold = \"open\"\n");
    let kid = view(&house, &who("kid", Role::Member));
    assert_eq!(ids(&kid), ["alarm"]);
    assert_eq!(sources(&kid.providers.alerts), ["alarm"]);
    // Who sees the games is said by their section, as before.
    assert_eq!(sources(&kid.providers.games), ["arcade"]);
    assert_eq!(apps(&kid).await.len(), 1);
    assert!(kid.declared_agents.is_empty());
    // Also where no rule was written.
    let plain = lab("");
    let kid = view(&plain, &who("kid", Role::Member));
    assert!(ids(&kid).is_empty() && kid.providers.alerts.is_empty());
    assert_eq!(sources(&kid.providers.games), ["arcade"]);
}

#[test]
fn equal_grants_make_one_view_and_a_program_has_its_persons() {
    let house = lab("[services.alarm]\npeople = { ana = \"read\", bo = \"read\" }\n");
    let (ana, bo) = (who("ana", Role::Viewer), who("bo", Role::Viewer));
    let of = |subject| house.visible_to(&subject);
    assert_eq!(of(Subject::person(&ana)), of(Subject::person(&bo)));
    let tv = who("ana/tv", Role::Viewer);
    let program = |kind, owner| of(Subject::program(&tv, kind, owner));
    assert_eq!(
        program(ActorKind::Client, Some("ana")),
        of(Subject::person(&ana))
    );
    // The rule does not say agents = true.
    let agent = program(ActorKind::Agent, Some("ana"));
    assert!(!agent.allows("alarm", None, Level::Discover));
    assert_eq!(agent, program(ActorKind::Client, None));
    assert_eq!(agent, of(Subject::nobody()));
}

#[test]
fn addresses_overlap_by_host_port_and_path() {
    let same = "https://nas.example.org/diary";
    for other in [
        "https://NAS.example.org:443/diary/",
        "https://nas.example.org/diary/today?x=1",
        "https://nas.example.org",
    ] {
        assert!(overlap(same, other), "{other}");
    }
    for other in [
        "https://nas.example.org/diary-of-bo",
        "https://nas.example.org/wiki",
        "https://nas.example.org:8443/diary",
        "https://example.org/diary",
    ] {
        assert!(!overlap(same, other), "{other}");
    }
}

/// What another service says by host is cut like an address, on any port,
/// unless something they may open is at that host too.
#[test]
fn a_host_that_leads_only_to_what_is_closed_is_withheld() {
    let forward: paapeos_core::forward_auth::ForwardAuth = toml::from_str(
        "[apps.arcade]\nhost = \"play.example.org\"\nservice = \"arcade\"\n\
         [apps.cluster]\nhost = \"nodes.example.org\"\nservice = \"cluster\"\n",
    )
    .unwrap();
    let house = lab(
        "[services.alarm]\n[services.arcade]\nhousehold = \"discover\"\n\
         [links.the-arcade]\n",
    );
    let house = Arc::try_unwrap(house).unwrap_or_else(|_| panic!("held twice"));
    let house = Arc::new(house.with_sign_in(&forward, None, Vec::new()));
    let bo = view(&house, &who("bo", Role::Viewer));
    for url in [
        "https://play.example.org",
        "http://PLAY.example.org:8080/today",
        "https://play.example.org./",
    ] {
        assert!(bo.withholds(url), "{url}");
        assert!(!house.withholds(url), "{url}");
    }
    assert!(!bo.withholds("https://nodes.example.org"));
    // The host in front of it, and its own.
    for host in [
        "play.example.org",
        "Play.example.org.",
        "arcade.example.org",
    ] {
        assert!(bo.withholds_host(host), "{host}");
        assert!(!house.withholds_host(host), "{host}");
    }
    for host in ["nodes.example.org", "wiki.example.org", "example.org"] {
        assert!(!bo.withholds_host(host), "{host}");
    }
    let mut hosts = vec!["play.example.org".to_string(), "wiki.example.org".into()];
    assert!(bo.tells_hosts(&mut hosts));
    assert_eq!(hosts, ["wiki.example.org"]);
    assert!(!bo.tells_hosts(&mut vec!["play.example.org".into()]));
    assert!(bo.tells_hosts(&mut Vec::new()));
    // A link they are given leads there too, so the host is no secret.
    let given = lab("[services.alarm]\n[links.alarm-page]\nhousehold = \"open\"\n");
    let bo = view(&given, &who("bo", Role::Viewer));
    assert!(bo.withholds("https://alarm.example.org"));
    assert!(!bo.withholds_host("alarm.example.org"));
}

#[test]
fn the_settings_name_no_hidden_service_but_to_who_administers_them() {
    let house = lab("[services.alarm]\n");
    let ops = who("ops", Role::Operator);
    let shown = view(&house, &ops);
    let table: toml::Table =
        toml::from_str("[[services]]\nid = \"alarm\"\n[[services]]\nid = \"cluster\"\n").unwrap();
    let mut version = Version::empty();
    version.keys = ["services.alarm", "services.cluster", "server.shell"]
        .map(String::from)
        .to_vec();
    let cut = shown.cut_settings(table.clone());
    assert_eq!(cut["services"].as_array().unwrap().len(), 1);
    let in_person = Asker::person(ops.clone());
    let agents = Asker {
        kind: Some(ActorKind::Agent),
        ..in_person.clone()
    };
    for asker in [&in_person, &agents] {
        assert_eq!(
            shown.cut_version(asker, version.clone()).keys,
            ["services.cluster", "server.shell"]
        );
    }
    let reason = |text: &str| shown.cut_reason(Some(text.into())).unwrap();
    assert!(!reason("service \"alarm\": no such adapter").contains("alarm"));
    assert_eq!(reason("[server] shell"), "[server] shell");
    let asker = |kind| Asker {
        kind: Some(kind),
        ..Asker::person(ops.clone())
    };
    for kind in [ActorKind::Person, ActorKind::Client] {
        let all = shown.administered_by(&asker(kind));
        assert_eq!(all.cut_settings(table.clone()), table);
    }
    let agent = shown.administered_by(&asker(ActorKind::Agent));
    assert!(!agent.names_setting("services.alarm"));
    let viewer = Asker::person(who("vi", Role::Viewer));
    assert!(!shown
        .administered_by(&viewer)
        .names_setting("services.alarm"));
}

/// Settings that take every change and build nothing.
struct Kept;

#[async_trait]
impl crate::settings::Prepared for Kept {
    fn notes(&self) -> Vec<String> {
        Vec::new()
    }
    async fn swap(self: Box<Self>) {}
}

#[async_trait]
impl crate::settings::Apply for Kept {
    async fn prepare(&self, _: &toml::Table) -> Result<Box<dyn crate::settings::Prepared>, String> {
        Ok(Box::new(Kept))
    }
    async fn probe(&self, _: &toml::Table, _: &str) -> Result<crate::settings::Probe, String> {
        Err("nobody asks".into())
    }
}

/// A lab without rules, where `ops` changed `cluster` in Settings, and added
/// `diary` for ana alone and took it out again: its rule went with it.
async fn once_private() -> Arc<Service> {
    use crate::settings::{Edit, Settings};
    use paapeos_core::settings::{Policy, ServiceRequest};
    let store = Arc::new(paapeos_store::MemoryStore::default());
    let file = "[[services]]\nid = \"cluster\"\nadapter = \"web\"\nurl = \"http://192.0.2.7\"\n[people.ana]\nrole = \"viewer\"\n";
    let settings = Settings::new(
        store.clone(),
        store.clone(),
        toml::from_str(file).unwrap(),
        Policy::default(),
        Arc::new(Kept),
        Version::empty(),
        None,
    );
    let diary = ServiceRequest {
        id: "diary".into(),
        adapter: Some("web".into()),
        url: Some("http://192.0.2.8".into()),
        private_to: Some("ana".into()),
        ..ServiceRequest::default()
    };
    let cluster = ServiceRequest {
        id: "cluster".into(),
        name: Some("The rack".into()),
        ..ServiceRequest::default()
    };
    let remove = Edit::Remove { id: "diary".into() };
    let edits = [Edit::Service(cluster), Edit::Service(diary), remove];
    for (version, edit) in (0..).zip(edits) {
        settings
            .save(&who("ops", Role::Operator), version, edit, false)
            .await
            .unwrap();
    }
    let service = Arc::into_inner(lab("")).unwrap();
    Arc::new(service.with_audit(store).with_settings(Arc::new(settings)))
}

#[tokio::test]
async fn a_private_service_that_is_gone_is_named_only_to_who_administers() {
    use crate::screens::Texts;
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::settings::SettingsPart;
    let house = once_private().await;
    let i18n = I18n::load().unwrap();
    let asker = |name, role, kind| Asker {
        kind: Some(kind),
        ..Asker::person(who(name, role))
    };
    for (asker, all) in [
        (asker("vi", Role::Viewer, ActorKind::Person), false),
        // One that `[settings] agents` may name.
        (asker("helper", Role::Operator, ActorKind::Agent), false),
        (asker("ops", Role::Operator, ActorKind::Person), true),
        (asker("ops/phone", Role::Operator, ActorKind::Client), true),
    ] {
        // No rule is left, so nobody has a view of their own.
        let service = house.administered_by(&asker);
        let versions = house.settings().unwrap().history().await.unwrap();
        let named: Vec<&String> = versions
            .iter()
            .flat_map(|version| &version.keys)
            .filter(|key| service.tells_setting(&asker, key))
            .collect();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "Lab",
            adapters: &[],
            caller: asker.principal(),
            asker: &asker,
        };
        let part = Some(SettingsPart::History);
        let (status, screen) = house.settings_screen(&tx, part, None).await;
        assert_eq!(status, 200);
        let log = house.audit_for(&asker, &AuditFilter::default(), 100).await;
        let log: Vec<String> = log
            .ready()
            .unwrap()
            .iter()
            .map(|event| event.target.clone())
            .collect();
        for (place, said) in [
            ("history", format!("{named:?}")),
            ("screen", serde_json::to_string(&screen).unwrap()),
            ("audit log", format!("{log:?}")),
        ] {
            let who = format!("{:?}, {place}: {said}", asker.principal());
            // By its key, or by its name on a screen.
            let said = said.to_lowercase();
            assert_eq!(said.contains("diary"), all, "{who}");
            let cluster = said.contains("services.cluster") || said.contains("service the rack");
            assert!(cluster, "{who}");
        }
        // Of what is gone, that a service changed.
        assert_eq!(
            log.iter()
                .any(|target| target.contains("services, ") || target == "services"),
            !all,
            "{log:?}"
        );
    }
}

#[tokio::test]
async fn who_has_something_hidden_reads_only_their_own_audit() {
    use paapeos_core::model::AuditOutcome;
    use paapeos_core::ports::AuditLog;
    let store = Arc::new(paapeos_store::MemoryStore::default());
    for actor in ["ana", "ops"] {
        let event = AuditEvent {
            id: String::new(),
            at: "2026-12-17T10:00:00Z".into(),
            actor: actor.into(),
            action: "workload.restart".into(),
            target: "cluster/web/alarm".into(),
            outcome: AuditOutcome::Succeeded,
            via: None,
            reason: None,
            operation: None,
        };
        store.record(event).await.unwrap();
    }
    let audited = |rules: &str| {
        let service = Arc::into_inner(lab(rules)).unwrap();
        Arc::new(service.with_audit(store.clone()))
    };
    let read = |service: Arc<Service>, name: &'static str, role, actor: Option<&str>| {
        let filter = AuditFilter {
            actor: actor.map(str::to_string),
            ..AuditFilter::default()
        };
        async move {
            let who = who(name, role);
            let view = view(&service, &who);
            match view.audit_for(&Asker::person(who), &filter, 10).await {
                Section::Ready(events) => events.into_iter().map(|one| one.actor).collect(),
                _ => vec!["not ready".to_string()],
            }
        }
    };
    let hidden = audited("[services.alarm.people]\nops = \"operate\"\n");
    assert_eq!(
        read(hidden.clone(), "ana", Role::Viewer, None).await,
        ["ana"]
    );
    assert!(read(hidden.clone(), "ana", Role::Viewer, Some("ops"))
        .await
        .is_empty());
    assert_eq!(read(hidden, "ops", Role::Operator, None).await.len(), 2);
    // Granted more than a viewer has: nothing is hidden from them. An
    // operator administers also what they do not see.
    let more = audited("[services.alarm.people]\nana = \"operate\"\n");
    assert_eq!(read(more.clone(), "ana", Role::Viewer, None).await.len(), 2);
    assert_eq!(read(more, "ops", Role::Operator, None).await.len(), 2);
}

/// Where a rule names the service for the caller it decides, whatever their
/// role; where none does, the role decides as before there were rules.
#[test]
fn a_rule_decides_who_acts_on_what_it_names_and_the_role_on_the_rest() {
    use Decision::{Allowed, ByRole, ByRule, Hidden};
    let house = lab("[services.cluster.people]\n\
         ana = \"operate\"\nbo = \"read\"\ncy = \"none\"\ndi = \"discover\"\n\
         eva = { may = \"operate\", only = [\"alerts\"] }\n");
    let cluster = Some(Capability::Cluster);
    let alerts = Some(Capability::Alerts);
    for (name, role, capability, decided) in [
        ("ana", Role::Member, cluster, Allowed),
        ("ana", Role::Viewer, None, Allowed),
        ("ana", Role::Operator, cluster, Allowed),
        ("bo", Role::Member, cluster, ByRule),
        ("bo", Role::Operator, cluster, ByRule),
        ("bo", Role::Operator, None, ByRule),
        // Hidden is as never there: a role that acts nowhere is refused
        // first, and one that acts finds nothing.
        ("cy", Role::Member, cluster, ByRole),
        ("cy", Role::Operator, cluster, Hidden),
        ("cy", Role::Operator, None, Hidden),
        ("di", Role::Operator, cluster, Hidden),
        ("di", Role::Operator, None, ByRule),
        // Only some capabilities: neither the others nor the service itself.
        ("eva", Role::Member, alerts, Allowed),
        ("eva", Role::Member, cluster, ByRole),
        ("eva", Role::Operator, cluster, Hidden),
        ("eva", Role::Member, None, ByRule),
        ("eva", Role::Operator, None, ByRule),
    ] {
        let who = who(name, role);
        let view = view(&house, &who);
        let said = view.may_act_on(&who, "cluster", capability);
        assert_eq!(said, decided, "{name} {role:?} {capability:?}");
        // What no rule names, and what was never there: the role.
        let by_role = if role.may_act() { Allowed } else { ByRole };
        for id in ["alarm", "never-there"] {
            assert_eq!(view.may_act_on(&who, id, alerts), by_role, "{name} {id}");
        }
    }
    // A program let in to read never acts, whatever its person may do.
    let tv = who("ana/tv", Role::Viewer);
    let subject = Subject::program(&tv, ActorKind::Client, Some("ana"));
    let view = house.viewed(&house.visible_to(&subject));
    assert_eq!(view.may_act_on(&tv, "cluster", cluster), ByRule);
}
