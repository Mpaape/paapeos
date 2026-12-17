//! The Security use cases against fakes: who may declare and apply, what
//! is refused, and an apply that breaks something and is undone.

use super::*;
use crate::{ActionLimit, Providers};
use async_trait::async_trait;
use paapeos_core::exposure::enforce::{Change, ReachEnforcer};
use paapeos_core::exposure::reach::{PageProbe, PageProber, PublishedRoutes, Route, RouteKind};
use paapeos_core::exposure::Network;
use paapeos_core::model::Role;
use paapeos_core::network::Source;
use paapeos_core::ports::{AuditLog, ProviderResult};
use paapeos_core::service::ServiceInfo;
use paapeos_store::MemoryStore;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

struct Routes(Vec<Route>);

#[async_trait]
impl PublishedRoutes for Routes {
    async fn published(&self) -> ProviderResult<Published> {
        Ok(Published {
            routes: self.0.clone(),
            listeners: vec![],
        })
    }
}

/// Answers every page, until the change is written when `breaks`.
#[derive(Default)]
struct Pages {
    sign_in: bool,
    broken: AtomicBool,
}

#[async_trait]
impl PageProber for Pages {
    async fn probe(&self, url: &str) -> PageProbe {
        let answers = !self.broken.load(Ordering::SeqCst);
        PageProbe {
            url: url.into(),
            answers,
            status: answers.then_some(200),
            plain_http: url.starts_with("http:"),
            asks_sign_in: Some(self.sign_in),
            admin: false,
            password_field: false,
            error: (!answers).then(|| "no answer".to_string()),
        }
    }
}

#[derive(Default)]
struct Enforcer {
    calls: Mutex<Vec<String>>,
    breaks: Option<Arc<Pages>>,
}

#[async_trait]
impl ReachEnforcer for Enforcer {
    async fn plan(&self, target: &Target) -> ProviderResult<Plan> {
        let refusal = (target.reach != Reach::Internet)
            .then(|| paapeos_core::exposure::enforce::allow_list_refusal(&target.routes))
            .flatten();
        Ok(Plan {
            service: target.service.clone(),
            reach: target.reach,
            changes: vec![Change {
                object: "NetworkPolicy media/paapeos-reach-player".into(),
                before: None,
                after: Some("{}".into()),
            }],
            refusal,
        })
    }
    async fn apply(&self, _: &Plan) -> ProviderResult<()> {
        self.calls.lock().unwrap().push("apply".into());
        if let Some(pages) = &self.breaks {
            pages.broken.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
    async fn undo(&self, _: &Plan) -> ProviderResult<()> {
        self.calls.lock().unwrap().push("undo".into());
        if let Some(pages) = &self.breaks {
            pages.broken.store(false, Ordering::SeqCst);
        }
        Ok(())
    }
}

fn route(client_address: Option<bool>, sign_in: Option<bool>) -> Route {
    Route {
        source: String::new(),
        kind: RouteKind::Proxy,
        name: "media/player".into(),
        hosts: vec!["player.home.example.org".into()],
        service: None,
        addresses: vec!["192.0.2.30".into()],
        public: None,
        sign_in,
        allow_list: vec![],
        client_address,
    }
}

struct Lab {
    service: Service,
    store: Arc<MemoryStore>,
    enforcer: Arc<Enforcer>,
}

fn lab(apply: bool, route: Route, pages: Arc<Pages>, breaks: bool) -> Lab {
    let store = Arc::new(MemoryStore::default());
    let enforcer = Arc::new(Enforcer {
        calls: Mutex::default(),
        breaks: breaks.then(|| pages.clone()),
    });
    let providers = Providers {
        routes: vec![Source::new(
            "cluster",
            "Cluster",
            Arc::new(Routes(vec![route])) as Arc<dyn PublishedRoutes>,
        )],
        enforcers: vec![Source::new(
            "cluster",
            "Cluster",
            enforcer.clone() as Arc<dyn ReachEnforcer>,
        )],
        ..Providers::default()
    };
    let settings = Settings {
        house_domains: vec!["home.example.org".into()],
        house_networks: vec![Network::parse("192.0.2.0/24").unwrap()],
        apply,
        ..Settings::default()
    };
    let mut part = SecurityPart::new(settings);
    part.prober = Some(pages);
    part.store = Some(store.clone());
    part.own_url = Some("https://paapeos.home.example.org".into());
    part.settle = Duration::from_millis(1);
    let service = Service::new(providers, Vec::new(), Duration::from_millis(500))
        .with_services(vec![ServiceInfo {
            id: "player".into(),
            name: "Player".into(),
            adapter: "web".into(),
            capabilities: vec![],
            modules: vec![],
            url: Some("https://player.home.example.org".into()),
            runs_on: None,
            health_url: None,
        }])
        .with_audit(store.clone())
        .with_action_limit(ActionLimit {
            burst: 100,
            window: Duration::from_secs(60),
        })
        .with_security(part);
    Lab {
        service,
        store,
        enforcer,
    }
}

fn who(role: Role) -> Principal {
    Principal {
        name: "ana".into(),
        role,
    }
}

fn open(reason: &str, confirm: bool) -> DeclareRequest {
    DeclareRequest {
        service: "player".into(),
        reach: Reach::Internet,
        reason: reason.into(),
        until: None,
        confirm,
    }
}

async fn actions(store: &MemoryStore) -> Vec<String> {
    let mut events = store.recent(100).await.unwrap();
    events.reverse();
    events
        .iter()
        .map(|e| format!("{} {:?}", e.action, e.outcome))
        .collect()
}

#[tokio::test]
async fn the_view_compares_and_says_what_is_not_known() {
    let lab = lab(false, route(Some(true), Some(false)), Arc::default(), false);
    let view = lab.service.security().await;
    let player = view.reach.service("player").unwrap();
    assert_eq!(player.declared, Reach::House);
    assert_eq!(player.observed, Some(Reach::House));
    assert!(view.concerns.is_empty(), "{:?}", view.concerns);
    // Without a source of routes, nothing is said to stay in the house.
    let bare = Service::new(Providers::default(), Vec::new(), Duration::from_millis(100))
        .with_services(lab.service.services.clone());
    let view = bare.security().await;
    assert_eq!(view.reach.not_known(), 1);
}

#[tokio::test]
async fn opening_needs_an_operator_a_reason_confirm_and_sign_in_in_front() {
    let lab = lab(false, route(Some(true), Some(false)), Arc::default(), false);
    let viewer = lab
        .service
        .declare_reach(&who(Role::Viewer), &open("family", true))
        .await
        .unwrap_err();
    assert!(matches!(
        viewer,
        ExposureError::Refused {
            forbidden: true,
            ..
        }
    ));
    for (request, field) in [
        (open("family", false), "confirm"),
        (open("  ", true), "reason"),
        (open("family", true), "reach"),
    ] {
        match lab
            .service
            .declare_reach(&who(Role::Operator), &request)
            .await
        {
            Err(ExposureError::Refused { field: got, .. }) => assert_eq!(got, field),
            other => panic!("{other:?}"),
        }
    }
    let past = DeclareRequest {
        until: Some(1),
        ..open("family", true)
    };
    assert!(lab
        .service
        .declare_reach(&who(Role::Operator), &past)
        .await
        .is_err());
    assert!(lab.service.declarations().await.unwrap().is_empty());
    let audited = actions(&lab.store).await;
    assert_eq!(audited.len(), 5);
    assert!(audited
        .iter()
        .all(|a| a.starts_with("exposure.declare Refused")));

    // Back to the house needs only an operator.
    let home = DeclareRequest {
        reach: Reach::House,
        ..open("", false)
    };
    lab.service
        .declare_reach(&who(Role::Operator), &home)
        .await
        .unwrap();
}

#[tokio::test]
async fn an_opening_behind_sign_in_is_recorded_with_who_and_when_it_ends() {
    let lab = lab(false, route(Some(true), Some(true)), Arc::default(), false);
    let until = time::now_unix() + 3_600;
    let declared = lab
        .service
        .declare_reach(
            &who(Role::Operator),
            &DeclareRequest {
                until: Some(until),
                ..open("family abroad", true)
            },
        )
        .await
        .unwrap();
    assert_eq!(declared.by, "ana");
    assert_eq!(declared.until, Some(until));
    let kept = lab.service.declarations().await.unwrap();
    assert_eq!(kept, vec![declared]);
    let view = lab.service.security().await;
    assert_eq!(
        view.reach.service("player").unwrap().declared,
        Reach::Internet
    );
    assert_eq!(
        actions(&lab.store).await,
        ["exposure.declare Requested", "exposure.declare Succeeded"]
    );
}

#[tokio::test]
async fn applying_is_off_by_default() {
    let lab = lab(false, route(Some(true), None), Arc::default(), false);
    let request = ApplyRequest {
        service: "player".into(),
        reach: None,
        confirm: true,
    };
    let refused = lab
        .service
        .apply_reach(&who(Role::Operator), &request)
        .await
        .unwrap_err();
    assert!(matches!(
        refused,
        ExposureError::Refused { field: "apply", .. }
    ));
    assert!(lab.enforcer.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_change_is_shown_first_then_written_and_checked() {
    let lab = lab(true, route(Some(true), None), Arc::default(), false);
    let mut request = ApplyRequest {
        service: "player".into(),
        reach: None,
        confirm: false,
    };
    let shown = lab
        .service
        .apply_reach(&who(Role::Operator), &request)
        .await
        .unwrap();
    assert_eq!(shown.outcome, ApplyOutcome::Planned);
    assert_eq!(shown.plan.changes.len(), 1);
    assert!(lab.enforcer.calls.lock().unwrap().is_empty());
    request.confirm = true;
    let applied = lab
        .service
        .apply_reach(&who(Role::Operator), &request)
        .await
        .unwrap();
    assert_eq!(applied.outcome, ApplyOutcome::Applied);
    assert_eq!(
        applied.checked,
        [
            "https://player.home.example.org",
            "https://paapeos.home.example.org"
        ]
    );
    assert_eq!(*lab.enforcer.calls.lock().unwrap(), ["apply"]);
    assert_eq!(
        actions(&lab.store).await,
        ["exposure.apply Requested", "exposure.apply Succeeded"]
    );
}

#[tokio::test]
async fn a_change_that_breaks_a_service_is_undone_by_itself() {
    let pages = Arc::new(Pages::default());
    let lab = lab(true, route(Some(true), None), pages.clone(), true);
    let request = ApplyRequest {
        service: "player".into(),
        reach: None,
        confirm: true,
    };
    let answer = lab
        .service
        .apply_reach(&who(Role::Operator), &request)
        .await
        .unwrap();
    assert_eq!(
        answer.outcome,
        ApplyOutcome::Undone {
            check: "https://player.home.example.org".into(),
            restored: true
        }
    );
    assert_eq!(*lab.enforcer.calls.lock().unwrap(), ["apply", "undo"]);
    assert!(!pages.broken.load(Ordering::SeqCst));
    let audited = actions(&lab.store).await;
    assert_eq!(audited[0], "exposure.apply Requested");
    assert_eq!(audited[1], "exposure.undo Succeeded");
    assert!(audited[2].starts_with("exposure.apply Failed"));
}

#[tokio::test]
async fn an_allow_list_is_refused_behind_a_proxy_that_loses_the_client_address() {
    for client_address in [Some(false), None] {
        let lab = lab(true, route(client_address, None), Arc::default(), false);
        let answer = lab
            .service
            .apply_reach(
                &who(Role::Operator),
                &ApplyRequest {
                    service: "player".into(),
                    reach: Some(Reach::House),
                    confirm: true,
                },
            )
            .await
            .unwrap();
        assert!(
            matches!(answer.outcome, ApplyOutcome::Refused { .. }),
            "{answer:?}"
        );
        assert!(lab.enforcer.calls.lock().unwrap().is_empty());
    }
}
