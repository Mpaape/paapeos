//! The network actions' rules, against a filter kept in memory (a fake for
//! the tests only).

use super::*;
use crate::{ActionLimit, Providers};
use async_trait::async_trait;
use paapeos_core::config::Network as NetworkConfig;
use paapeos_core::model::Role;
use paapeos_core::network::{FilterStatus, LocalRecord, NameCount, NameRule, Protection};
use paapeos_core::ports::{AuditLog, ProviderError};
use paapeos_store::MemoryStore;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Filter {
    calls: Mutex<Vec<String>>,
}

impl Filter {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    fn call(&self, what: String) -> ProviderResult<()> {
        self.calls.lock().unwrap().push(what);
        Ok(())
    }
}

#[async_trait]
impl DnsFilter for Filter {
    async fn status(&self) -> ProviderResult<FilterStatus> {
        Ok(FilterStatus {
            protection: Protection::On,
            resumes_in_seconds: None,
            queries: 10,
            blocked: 3,
        })
    }
    async fn top_blocked(&self, _count: usize) -> ProviderResult<Vec<NameCount>> {
        Ok(vec![NameCount {
            name: "ads.example.org".into(),
            count: 3,
        }])
    }
    async fn records(&self) -> ProviderResult<Vec<LocalRecord>> {
        Ok(Vec::new())
    }
    async fn rules(&self) -> ProviderResult<Vec<NameRule>> {
        Ok(Vec::new())
    }
    async fn pause(&self, duration: Duration) -> ProviderResult<()> {
        self.call(format!("pause {}", duration.as_secs()))
    }
    async fn resume(&self) -> ProviderResult<()> {
        self.call("resume".into())
    }
    async fn add_record(&self, record: &LocalRecord) -> ProviderResult<()> {
        self.call(format!("add {} {}", record.name, record.answer))
    }
    async fn remove_record(&self, record: &LocalRecord) -> ProviderResult<()> {
        self.call(format!("remove {} {}", record.name, record.answer))
    }
    async fn set_rule(&self, name: &str, list: Option<ListKind>) -> ProviderResult<()> {
        self.call(format!("rule {name} {:?}", list.map(ListKind::slug)))
    }
    async fn queries(&self, _limit: usize) -> ProviderResult<Vec<QueryEntry>> {
        Ok(vec![QueryEntry {
            at: None,
            client: "192.0.2.44".into(),
            name: "private.example.org".into(),
            blocked: false,
        }])
    }
}

fn setup(query_log: bool) -> (Service, Arc<Filter>, Arc<MemoryStore>) {
    let filter = Arc::new(Filter::default());
    let store = Arc::new(MemoryStore::default());
    let providers = Providers {
        filters: vec![Source::new(
            "dns",
            "Home DNS",
            filter.clone() as Arc<dyn DnsFilter>,
        )],
        ..Providers::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_millis(500))
        .with_network(NetworkConfig {
            query_log,
            ..NetworkConfig::default()
        })
        .with_audit(store.clone());
    (service, filter, store)
}

fn who(role: Role) -> Principal {
    Principal {
        name: "ana".into(),
        role,
    }
}

fn pause(minutes: u32, confirm: bool) -> ActionRequest {
    ActionRequest {
        action: NetworkAction::PauseFiltering {
            source: "dns".into(),
            minutes,
        },
        confirm,
    }
}

#[tokio::test]
async fn an_operator_who_confirmed_pauses_and_both_steps_are_audited() {
    let (service, filter, store) = setup(false);
    let answer = service
        .network_act(&who(Role::Operator), pause(15, true))
        .await
        .unwrap();
    assert_eq!(answer.event.outcome, AuditOutcome::Succeeded);
    assert_eq!(filter.calls(), vec!["pause 900"]);
    let events = store.recent(10).await.unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].action, "network.filter.pause");
    assert_eq!(events[0].target, "dns for 15 min");
    assert_eq!(events[1].outcome, AuditOutcome::Requested);
}

#[tokio::test]
async fn viewers_unconfirmed_and_unknown_sources_are_refused_and_audited() {
    let (service, filter, store) = setup(false);
    let refused = |answer: ActionAnswer| matches!(answer.event.outcome, AuditOutcome::Refused(_));
    assert!(refused(
        service
            .network_act(&who(Role::Viewer), pause(15, true))
            .await
            .unwrap()
    ));
    assert!(refused(
        service
            .network_act(&who(Role::Operator), pause(15, false))
            .await
            .unwrap()
    ));
    assert!(refused(
        service
            .network_act(&who(Role::Operator), pause(0, true))
            .await
            .unwrap()
    ));
    let elsewhere = ActionRequest {
        action: NetworkAction::ResumeFiltering {
            source: "other".into(),
        },
        confirm: true,
    };
    assert!(refused(
        service
            .network_act(&who(Role::Operator), elsewhere)
            .await
            .unwrap()
    ));
    assert!(filter.calls().is_empty(), "nothing reached the filter");
    assert_eq!(store.recent(10).await.unwrap().len(), 4);
}

#[tokio::test]
async fn names_and_records_are_checked_before_the_filter_hears_of_them() {
    let (service, filter, _) = setup(false);
    let act = |action| ActionRequest {
        action,
        confirm: true,
    };
    let operator = who(Role::Operator);
    let bad_rule = service
        .network_act(
            &operator,
            act(NetworkAction::ListName {
                source: "dns".into(),
                name: "||evil^\n@@||x".into(),
                list: ListKind::Block,
            }),
        )
        .await
        .unwrap();
    assert!(matches!(bad_rule.event.outcome, AuditOutcome::Refused(_)));
    let bad_record = service
        .network_act(
            &operator,
            act(NetworkAction::AddRecord {
                source: "dns".into(),
                name: "nas.example.org".into(),
                answer: "somewhere".into(),
            }),
        )
        .await
        .unwrap();
    assert!(matches!(bad_record.event.outcome, AuditOutcome::Refused(_)));
    service
        .network_act(
            &operator,
            act(NetworkAction::ListName {
                source: "dns".into(),
                name: "Ads.Example.ORG.".into(),
                list: ListKind::Allow,
            }),
        )
        .await
        .unwrap();
    service
        .network_act(
            &operator,
            act(NetworkAction::AddRecord {
                source: "dns".into(),
                name: "NAS.example.org".into(),
                answer: " 192.0.2.10 ".into(),
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        filter.calls(),
        vec![
            "rule ads.example.org Some(\"allow\")",
            "add nas.example.org 192.0.2.10"
        ]
    );
}

#[tokio::test]
async fn actions_are_throttled_per_caller() {
    let (service, _, _) = setup(false);
    let service = service.with_action_limit(ActionLimit {
        burst: 1,
        window: Duration::from_secs(60),
    });
    let operator = who(Role::Operator);
    service
        .network_act(&operator, pause(5, true))
        .await
        .unwrap();
    assert!(matches!(
        service.network_act(&operator, pause(5, true)).await,
        Err(ActionError::TooMany { .. })
    ));
}

#[tokio::test]
async fn the_query_log_is_off_by_default_and_its_read_is_audited_without_queries() {
    let (service, _, _) = setup(false);
    assert_eq!(
        service
            .filter_queries(&who(Role::Operator), "dns", 10)
            .await,
        Err(QueryLogError::Off)
    );
    let (service, _, store) = setup(true);
    assert_eq!(
        service.filter_queries(&who(Role::Viewer), "dns", 10).await,
        Err(QueryLogError::Forbidden)
    );
    let queries = service
        .filter_queries(&who(Role::Operator), "dns", 10)
        .await
        .unwrap();
    assert_eq!(queries[0].name, "private.example.org");
    let events = store.recent(10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].action, QUERIES_ACTION);
    let written = serde_json::to_string(&events).unwrap();
    assert!(!written.contains("private.example.org"));
    assert!(!written.contains("192.0.2.44"));
}

#[tokio::test]
async fn the_module_lists_each_filter_and_the_detail_is_on_demand() {
    let (service, _, _) = setup(false);
    let network = service.network().await;
    assert_eq!(network.filters.len(), 1);
    assert_eq!(network.filters[0].id, "dns");
    let detail = service.network_filter("dns").await.unwrap();
    assert_eq!(detail.top_blocked.ready().unwrap().len(), 1);
    assert!(
        !detail.leases.is_configured(),
        "a filter without DHCP has no leases"
    );
    assert!(service.network_filter("nope").await.is_none());
    let _ = ProviderError::Unsupported(String::new());
}

const SECRET: &str = "PRIVATE-KEY-NEVER-KEPT";

#[derive(Default)]
struct Mesh {
    calls: Mutex<Vec<String>>,
    read_only: bool,
}

#[async_trait]
impl AccessPath for Mesh {
    fn kind(&self) -> paapeos_core::network::AccessKind {
        paapeos_core::network::AccessKind::Mesh
    }
    fn read_only(&self) -> bool {
        self.read_only
    }
    async fn peers(&self) -> ProviderResult<Vec<paapeos_core::network::Peer>> {
        Ok(Vec::new())
    }
    async fn endpoint(&self) -> ProviderResult<Option<paapeos_core::network::access::Endpoint>> {
        Ok(Some(paapeos_core::network::access::Endpoint {
            host: "vpn.example.org".into(),
            addresses: vec!["192.168.77.9".parse().unwrap()],
        }))
    }
    async fn enrol(&self, device: &str) -> ProviderResult<Enrolment> {
        self.calls.lock().unwrap().push(format!("enrol {device}"));
        Ok(Enrolment {
            device: device.into(),
            peer: None,
            format: paapeos_core::network::access::ConfigFormat::Command,
            config: format!("join --key {SECRET}"),
            expires: None,
        })
    }
    async fn revoke(&self, peer: &str) -> ProviderResult<()> {
        self.calls.lock().unwrap().push(format!("revoke {peer}"));
        Ok(())
    }
}

fn with_mesh(remote_access: bool) -> (Service, Arc<Mesh>, Arc<MemoryStore>) {
    with_a_mesh(remote_access, Mesh::default())
}

fn with_a_mesh(remote_access: bool, mesh: Mesh) -> (Service, Arc<Mesh>, Arc<MemoryStore>) {
    let mesh = Arc::new(mesh);
    let store = Arc::new(MemoryStore::default());
    let providers = Providers {
        access: vec![Source::new(
            "vpn",
            "Mesh",
            mesh.clone() as Arc<dyn AccessPath>,
        )],
        ..Providers::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_millis(500))
        .with_network(NetworkConfig {
            remote_access,
            ..NetworkConfig::default()
        })
        .with_audit(store.clone());
    (service, mesh, store)
}

fn enrol(device: &str) -> ActionRequest {
    ActionRequest {
        action: NetworkAction::EnrolDevice {
            source: "vpn".into(),
            device: device.into(),
        },
        confirm: true,
    }
}

#[tokio::test]
async fn enrolling_is_off_by_default_and_revoking_is_not() {
    let (service, mesh, _) = with_mesh(false);
    let operator = who(Role::Operator);
    let refused = service
        .network_act(&operator, enrol("phone"))
        .await
        .unwrap();
    assert!(
        matches!(refused.event.outcome, AuditOutcome::Refused(ref why) if why.contains("remote_access"))
    );
    assert!(refused.enrolment.is_none());
    let revoke = ActionRequest {
        action: NetworkAction::RevokePeer {
            source: "vpn".into(),
            peer: "12".into(),
        },
        confirm: true,
    };
    let revoked = service.network_act(&operator, revoke).await.unwrap();
    assert_eq!(revoked.event.outcome, AuditOutcome::Succeeded);
    assert_eq!(*mesh.calls.lock().unwrap(), vec!["revoke 12"]);
}

/// What a rule grants on one filter, or on one way in, is that one's alone,
/// for whom it names, and the screens offer exactly it.
#[tokio::test]
async fn a_rule_says_who_acts_on_a_filter_and_on_a_way_in() {
    use paapeos_core::access::Subject;
    let filters = ["dns", "dns2"].map(|_| Arc::new(Filter::default()));
    let mesh = Arc::new(Mesh::default());
    let port = |n: usize| filters[n].clone() as Arc<dyn DnsFilter>;
    let providers = Providers {
        filters: vec![
            Source::new("dns", "Home DNS", port(0)),
            Source::new("dns2", "Other DNS", port(1)),
        ],
        access: vec![Source::new(
            "vpn",
            "Mesh",
            mesh.clone() as Arc<dyn AccessPath>,
        )],
        ..Providers::default()
    };
    let store = Arc::new(MemoryStore::default());
    let rules = "[services.dns.people]\nbo = \"operate\"\ncy = \"read\"\n\
         eva = { may = \"operate\", only = [\"access\"] }\n\
         [services.vpn.people]\ndi = \"operate\"\ncy = \"read\"\n";
    let house = Arc::new(
        Service::new(providers, Vec::new(), Duration::from_millis(500))
            .with_audit(store.clone())
            .with_action_limit(ActionLimit {
                burst: 100,
                window: Duration::from_secs(60),
            })
            .with_access(toml::from_str(rules).unwrap()),
    );
    let on = |source: &str| ActionRequest {
        action: NetworkAction::PauseFiltering {
            source: source.into(),
            minutes: 5,
        },
        confirm: true,
    };
    let revoke = || ActionRequest {
        action: NetworkAction::RevokePeer {
            source: "vpn".into(),
            peer: "p1".into(),
        },
        confirm: true,
    };
    // Whom, and what they carry out of: dns, dns2, vpn.
    for (name, role, acts) in [
        ("bo", Role::Member, [true, false, false]),
        ("bo", Role::Viewer, [true, false, false]),
        ("di", Role::Member, [false, false, true]),
        ("cy", Role::Member, [false, false, false]),
        ("cy", Role::Operator, [false, true, false]),
        ("eva", Role::Member, [false, false, false]),
        ("eva", Role::Operator, [false, true, false]),
        ("zoe", Role::Member, [false, false, false]),
        ("zoe", Role::Operator, [false, true, false]),
    ] {
        let who = Principal {
            name: name.into(),
            role,
        };
        let view = house.viewed(&house.visible_to(&Subject::person(&who)));
        for (request, wanted) in [on("dns"), on("dns2"), revoke()].into_iter().zip(acts) {
            let source = request.action.source().to_string();
            let capability = capability_of(&request.action);
            let calls = || {
                filters.iter().map(|one| one.calls().len()).sum::<usize>()
                    + mesh.calls.lock().unwrap().len()
            };
            let before = calls();
            let unconfirmed = ActionRequest {
                confirm: false,
                ..request.clone()
            };
            let answer = view.network_act(&who, unconfirmed).await.unwrap();
            assert!(matches!(answer.event.outcome, AuditOutcome::Refused(_)));
            let answer = view.network_act(&who, request).await.unwrap();
            let ran = answer.event.outcome == AuditOutcome::Succeeded;
            assert_eq!(ran, wanted, "{name} {role:?} {source}: {answer:?}");
            assert_eq!(calls() - before, usize::from(wanted));
            assert_eq!(
                view.may_act_on_network(Some(&who), &source, capability),
                wanted,
                "the button: {name} {role:?} {source}"
            );
        }
        // One hidden answers a role that acts as one that was never there.
        if name == "zoe" && role == Role::Operator {
            let told = |source: &str| {
                let request = on(source);
                let (view, who) = (&view, &who);
                async move { view.network_act(who, request).await.unwrap().event.outcome }
            };
            let (AuditOutcome::Refused(hidden), AuditOutcome::Refused(absent)) =
                (told("dns").await, told("never").await)
            else {
                panic!("both are refused");
            };
            assert_eq!(hidden.replace("dns", "never"), absent);
        }
    }
}

#[tokio::test]
async fn an_enrolment_is_given_once_and_its_secret_is_never_kept() {
    let (service, mesh, store) = with_mesh(true);
    let operator = who(Role::Operator);
    let bad = service
        .network_act(&operator, enrol("my phone"))
        .await
        .unwrap();
    assert!(matches!(bad.event.outcome, AuditOutcome::Refused(_)));
    let answer = service
        .network_act(&operator, enrol("phone"))
        .await
        .unwrap();
    assert_eq!(answer.event.outcome, AuditOutcome::Succeeded);
    assert!(answer.enrolment.unwrap().config.contains(SECRET));
    assert_eq!(*mesh.calls.lock().unwrap(), vec!["enrol phone"]);
    let audit = serde_json::to_string(&store.recent(20).await.unwrap()).unwrap();
    assert!(audit.contains("network.access.enrol"));
    assert!(!audit.contains(SECRET), "the secret reached the audit log");
    let network = serde_json::to_string(&service.network().await).unwrap();
    assert!(!network.contains(SECRET));
    let probe = &service.network().await.access[0].probe;
    assert!(
        !probe.ready().unwrap().works,
        "a private address cannot work from outside"
    );
}

#[tokio::test]
async fn a_way_in_paapeos_only_reads_is_never_asked_to_enrol_or_revoke() {
    let (service, mesh, _) = with_a_mesh(
        true,
        Mesh {
            read_only: true,
            ..Mesh::default()
        },
    );
    let operator = who(Role::Operator);
    let enrolled = service
        .network_act(&operator, enrol("phone"))
        .await
        .unwrap();
    assert!(
        matches!(enrolled.event.outcome, AuditOutcome::Refused(ref why) if why.contains("only reads"))
    );
    let revoke = ActionRequest {
        action: NetworkAction::RevokePeer {
            source: "vpn".into(),
            peer: "12".into(),
        },
        confirm: true,
    };
    let revoked = service.network_act(&operator, revoke).await.unwrap();
    assert!(matches!(revoked.event.outcome, AuditOutcome::Refused(_)));
    assert!(mesh.calls.lock().unwrap().is_empty(), "nothing was asked");
    let view = &service.network().await.access[0];
    assert!(view.read_only);
    assert!(
        !view.keys.is_configured(),
        "a way in without keys of its own says so"
    );
}
