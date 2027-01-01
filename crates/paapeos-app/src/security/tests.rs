//! The Security use cases against fakes: who may declare and apply, what
//! is refused, and an apply that breaks something and is undone.

use super::*;
use crate::{ActionLimit, Providers};
use async_trait::async_trait;
use paapeos_core::exposure::enforce::Change;
use paapeos_core::exposure::reach::{InCluster, PageProbe, PageProber, PublishedRoutes, RouteKind};
use paapeos_core::exposure::within::ClusterService;
use paapeos_core::exposure::Network;
use paapeos_core::model::{Health, Role};
use paapeos_core::network::firewall::{Firewall, FirewallRule, PortForward, Zone};
use paapeos_core::ports::{AuditLog, ProviderError, ProviderResult};
use paapeos_core::service::ServiceInfo;
use paapeos_store::MemoryStore;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// A cluster, with what it says of its own services.
struct Clustered(Published);

#[async_trait]
impl PublishedRoutes for Clustered {
    async fn published(&self) -> ProviderResult<Published> {
        Ok(self.0.clone())
    }
}

struct Routes(Vec<Route>);

#[async_trait]
impl PublishedRoutes for Routes {
    async fn published(&self) -> ProviderResult<Published> {
        Ok(Published {
            routes: self.0.clone(),
            ..Published::default()
        })
    }
}

/// Answers every page, until the change is written when `breaks`.
#[derive(Default)]
struct Pages {
    sign_in: bool,
    broken: AtomicBool,
    /// When broken, answer 403 (an allow-list that locked people out)
    /// instead of nothing.
    forbids: bool,
    /// How long each probe takes.
    slow: Option<Duration>,
    /// How many times a page was asked.
    asked: std::sync::atomic::AtomicUsize,
}

#[async_trait]
impl PageProber for Pages {
    async fn probe(&self, url: &str) -> PageProbe {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if let Some(slow) = self.slow {
            tokio::time::sleep(slow).await;
        }
        let broken = self.broken.load(Ordering::SeqCst);
        if broken && self.forbids {
            return PageProbe {
                url: url.into(),
                answers: true,
                status: Some(403),
                ..PageProbe::default()
            };
        }
        let answers = !broken;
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
    /// The cluster answers no write.
    unreachable: AtomicBool,
}

impl Enforcer {
    fn written(&self) -> ProviderResult<()> {
        if self.unreachable.load(Ordering::SeqCst) {
            return Err(paapeos_core::ports::ProviderError::Unreachable(
                "no answer".into(),
            ));
        }
        Ok(())
    }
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
            cut_off: vec![],
            until_reload: false,
        })
    }
    async fn apply(&self, _: &Plan) -> ProviderResult<()> {
        self.calls.lock().unwrap().push("apply".into());
        if let Some(pages) = &self.breaks {
            pages.broken.store(true, Ordering::SeqCst);
        }
        self.written()
    }
    async fn undo(&self, _: &Plan) -> ProviderResult<()> {
        self.calls.lock().unwrap().push("undo".into());
        if let Some(pages) = &self.breaks {
            pages.broken.store(false, Ordering::SeqCst);
        }
        self.written()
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
        backends: vec![],
        public: None,
        sign_in,
        allow_list: vec![],
        client_address,
        asks: Vec::new(),
        sign_in_by: None,
        tls: None,
        may_take: Vec::new(),
        partial: false,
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
        unreachable: AtomicBool::new(false),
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
            place: None,
            id: "player".into(),
            name: "Player".into(),
            adapter: "web".into(),
            capabilities: vec![],
            modules: vec![],
            url: Some("https://player.home.example.org".into()),
            runs_on: None,
            health_url: None,
            url_is_page: true,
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

/// An application whose own address only the cluster reaches is not open on
/// the network: nothing asks for anybody, and Security says it apart.
#[tokio::test]
async fn an_address_only_the_cluster_reaches_is_a_note_and_no_concern() {
    use crate::screens::{security, settings};
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::presentation::ui::Block;

    let public = "https://paapeos.home.example.org";
    let inside = "http://player.media.svc:3000";
    let network = "http://192.0.2.21:3000";
    // What the cluster says of the port: nothing, when it was not read.
    let (alone, reached, not_told) = (Some(Some(false)), Some(Some(true)), Some(None));
    for (url, told, state) in [
        (inside, alone, SignInState::Required),
        (inside, reached, SignInState::Beside),
        (inside, not_told, SignInState::Unknown),
        (inside, None, SignInState::Unknown),
        (network, alone, SignInState::Beside),
    ] {
        let open = state == SignInState::Beside;
        let judged = state != SignInState::Unknown;
        let mut asks = route(None, Some(true));
        asks.asks = vec![vec![format!("{public}/forward-auth")]];
        let published = Published {
            routes: vec![asks],
            cluster: told
                .map(|port| ClusterService {
                    name: "player.media".into(),
                    addresses: Vec::new(),
                    ports: [(3000, port)].into(),
                    ours: true,
                })
                .into_iter()
                .collect(),
            ..Published::default()
        };
        let providers = Providers {
            routes: vec![Source::new(
                "cluster",
                "Cluster",
                Arc::new(Clustered(published)) as Arc<dyn PublishedRoutes>,
            )],
            ..Providers::default()
        };
        let link = paapeos_core::config::AppEntry {
            name: "Player".into(),
            url: url.into(),
            category: "apps".into(),
            place: None,
        };
        let entries = toml::from_str(
            "[apps.player]\nhost = \"player.home.example.org\"\nname = \"Player\"\nlink = \"player\"\n",
        );
        // The route is of the house: what is open to the internet is another
        // concern, with its own test.
        let mut part = SecurityPart::new(Settings {
            house_domains: vec!["home.example.org".into()],
            house_networks: vec![Network::parse("192.0.2.0/24").unwrap()],
            ..Settings::default()
        });
        part.prober = Some(Arc::new(Pages::default()));
        let service = Service::new(providers, vec![link], Duration::from_millis(500))
            .with_security(part)
            .with_sign_in(&entries.unwrap(), Some(public), Vec::new());

        let seen = service.sign_ins().await;
        let address = url.to_string();
        let wanted = if open {
            (state, Some(address), None)
        } else {
            let alone = judged;
            (state, None, Some(InCluster { address, alone }))
        };
        let [one] = &seen[..] else {
            panic!("{seen:?}");
        };
        assert_eq!((one.state, one.address.clone(), one.inside.clone()), wanted);

        let view = service.security().await;
        assert_eq!(view.concerns.is_empty(), !open, "{:?}", view.concerns);
        assert_eq!(view.inside.len(), usize::from(!open));
        let i18n = I18n::load().unwrap();
        let tx = crate::screens::Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let screen = security::overview(&tx, &view);
        let answer = |block: &&Block| matches!(block, Block::Hero { .. });
        let Some(Block::Hero { health, .. }) = screen.blocks.iter().find(answer) else {
            panic!("{screen:?}");
        };
        // What could not be judged is never said to be as declared; what is
        // open is to look at, as every other thing of the place is.
        let wanted = match state {
            SignInState::Beside => Health::Degraded,
            _ => Health::Unknown,
        };
        assert_eq!(*health, wanted);
        let shown = serde_json::to_string(&screen).unwrap();
        let not_safe = "that does not mean they are safe";
        assert_eq!(shown.contains(not_safe), !judged, "{shown}");
        let nothing = "Nothing on the network reaches these addresses.";
        assert_eq!(shown.contains(nothing), !open && judged, "{shown}");
        let sentence = if judged {
            format!(
                "{url} lets in without this server's sign-in, and only from inside the cluster."
            )
        } else {
            format!("{url} is an address of a cluster and lets in without this server's sign-in.")
        };
        let told = settings::sign_in(&tx, &seen, &Default::default(), &[], false);
        let told = serde_json::to_string(&told).unwrap();
        assert_eq!(told.contains("Open on the network"), open, "{told}");
        let required = state == SignInState::Required;
        assert_eq!(told.contains("Sign-in required"), required, "{told}");
        for shown in [shown, told] {
            assert_eq!(shown.contains(&sentence), !open, "{shown}");
        }
    }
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

fn apply(confirm: bool) -> ApplyRequest {
    ApplyRequest {
        service: "player".into(),
        reach: None,
        confirm,
    }
}

#[tokio::test]
async fn a_caller_that_gives_up_does_not_stop_the_check_or_the_undo() {
    let pages = Arc::new(Pages {
        slow: Some(Duration::from_millis(50)),
        ..Pages::default()
    });
    let lab = lab(true, route(Some(true), None), pages, true);
    // The caller gives up once the change is being written.
    let writing = async {
        while lab.enforcer.calls.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    let (operator, request) = (who(Role::Operator), apply(true));
    tokio::select! {
        biased;
        () = writing => {}
        answer = lab.service.apply_reach(&operator, &request) => {
            panic!("it answered before the caller gave up: {answer:?}")
        }
    }
    // What the undo needs is forgotten only after the undo, so waiting for
    // the call alone would sometimes find it still there.
    let settled = async {
        loop {
            let calls = lab.enforcer.calls.lock().unwrap().len();
            if calls == 2 && lab.store.get(PENDING_KEY).await.unwrap().is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), settled)
        .await
        .expect("the change is undone and nothing of it is left pending");
    assert_eq!(*lab.enforcer.calls.lock().unwrap(), ["apply", "undo"]);
}

#[tokio::test]
async fn a_refusal_that_was_not_there_before_counts_as_broken() {
    let pages = Arc::new(Pages {
        forbids: true,
        ..Pages::default()
    });
    let lab = lab(true, route(Some(true), None), pages, true);
    let answer = lab
        .service
        .apply_reach(&who(Role::Operator), &apply(true))
        .await
        .unwrap();
    assert!(
        matches!(answer.outcome, ApplyOutcome::Undone { restored: true, .. }),
        "{answer:?}"
    );
}

#[tokio::test]
async fn without_its_own_address_nothing_is_applied() {
    let mut lab = lab(true, route(Some(true), None), Arc::default(), false);
    lab.service.security.own_url = None;
    let answer = lab
        .service
        .apply_reach(&who(Role::Operator), &apply(true))
        .await
        .unwrap();
    assert_eq!(
        answer.outcome,
        ApplyOutcome::Refused {
            refusal: Refusal::NoOwnAddress
        }
    );
    assert!(lab.enforcer.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_reach_wider_than_declared_is_refused() {
    let lab = lab(true, route(Some(true), Some(true)), Arc::default(), false);
    let answer = lab
        .service
        .apply_reach(
            &who(Role::Operator),
            &ApplyRequest {
                service: "player".into(),
                reach: Some(Reach::Internet),
                confirm: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        answer.outcome,
        ApplyOutcome::Refused {
            refusal: Refusal::WiderThanDeclared {
                declared: Reach::House
            }
        }
    );
    assert!(lab.enforcer.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn unreadable_declarations_are_not_known_and_refuse_an_apply() {
    let lab = lab(true, route(Some(true), None), Arc::default(), false);
    lab.store
        .put(DECLARATIONS_KEY, b"not json".to_vec())
        .await
        .unwrap();
    let view = lab.service.security().await;
    let player = view.reach.service("player").unwrap();
    assert!(player
        .unknown
        .contains(&paapeos_core::exposure::reach::Unknown::DeclarationsUnreadable));
    assert_eq!(
        player.status(),
        paapeos_core::exposure::reach::Status::NotKnown
    );
    let answer = lab
        .service
        .apply_reach(&who(Role::Operator), &apply(true))
        .await
        .unwrap();
    assert_eq!(
        answer.outcome,
        ApplyOutcome::Refused {
            refusal: Refusal::DeclarationsNotKnown
        }
    );
}

#[tokio::test]
async fn a_change_left_unchecked_by_a_stop_is_put_back_at_start() {
    let lab = lab(true, route(Some(true), None), Arc::default(), false);
    let pending = serde_json::json!({
        "actor": "ana",
        "target": "player house",
        "plan": { "service": "player", "reach": "house", "changes": [] },
    });
    lab.store
        .put(PENDING_KEY, serde_json::to_vec(&pending).unwrap())
        .await
        .unwrap();
    lab.service.recover_reach().await;
    assert_eq!(*lab.enforcer.calls.lock().unwrap(), ["undo"]);
    assert!(lab.store.get(PENDING_KEY).await.unwrap().is_none());
    assert_eq!(actions(&lab.store).await, ["exposure.undo Succeeded"]);
}

/// What a rule grants on a service gives its reach: to declare it, and to
/// apply it for whom also acts on what publishes it. Never another's.
#[tokio::test]
async fn a_rule_says_who_changes_the_reach_of_a_service() {
    use paapeos_core::access::Subject;
    let Lab {
        service, enforcer, ..
    } = lab(true, route(Some(true), None), Arc::default(), false);
    let mut services = service.services.clone();
    services.push(ServiceInfo {
        id: "wiki".into(),
        ..services[0].clone()
    });
    let rules = "[services.player.people]\n\
         bo = \"operate\"\ndi = \"operate\"\ncy = \"read\"\nzoe = \"none\"\n\
         eva = { may = \"operate\", only = [\"media\"] }\n\
         [services.cluster.people]\ndi = \"operate\"\nbo = \"read\"\n\
         op = \"operate\"\ncy = \"operate\"\nzoe = \"operate\"\n\
         [services.wiki.people]\nzoe = \"none\"\nop = \"operate\"\n";
    let house = Arc::new(
        service
            .with_services(services)
            .with_access(toml::from_str(rules).unwrap()),
    );
    let (yes, no) = (None, Some("role"));
    // Whom; declaring player's; applying it; declaring wiki's.
    for (name, role, declares, applies, other) in [
        ("di", Role::Member, yes, yes, no),
        ("di", Role::Viewer, yes, yes, no),
        // On the service alone, nothing of what publishes it is written.
        ("bo", Role::Member, yes, Some("service"), no),
        ("cy", Role::Member, Some("service"), Some("service"), no),
        (
            "cy",
            Role::Operator,
            Some("service"),
            Some("service"),
            Some("service"),
        ),
        // Its media is not its reach.
        ("eva", Role::Member, Some("service"), Some("service"), no),
        ("zoe", Role::Member, no, no, no),
        (
            "zoe",
            Role::Operator,
            Some("service"),
            Some("service"),
            Some("service"),
        ),
        ("op", Role::Operator, Some("service"), Some("service"), yes),
    ] {
        let who = Principal {
            name: name.into(),
            role,
        };
        let view = house.viewed(&house.visible_to(&Subject::person(&who)));
        let what = format!("{name} {role:?}");
        let field = |error: ExposureError| match error {
            ExposureError::Refused { field, .. } => field,
            other => panic!("{what}: {other:?}"),
        };
        for (service, wanted) in [("player", declares), ("wiki", other)] {
            let home = DeclareRequest {
                service: service.into(),
                reach: Reach::House,
                ..open("", false)
            };
            let answer = view.declare_reach(&who, &home).await.map_err(field);
            assert_eq!(answer.err(), wanted, "{what} declares {service}");
            let offered = view.may_change_reach(Some(&who), service);
            assert_eq!(offered, wanted.is_none(), "{what} is offered {service}");
        }
        let before = enforcer.calls.lock().unwrap().len();
        let answer = view.apply_reach(&who, &apply(true)).await.map_err(field);
        assert_eq!(answer.err(), applies, "{what} applies");
        let after = enforcer.calls.lock().unwrap().len();
        assert_eq!(after > before, applies.is_none(), "{what} wrote");
    }
}

/// A proxy that does not answer.
struct Silent;

#[async_trait]
impl PublishedRoutes for Silent {
    async fn published(&self) -> ProviderResult<Published> {
        Err(ProviderError::Unreachable("no answer".into()))
    }
}

#[async_trait]
impl Firewall for Silent {
    async fn zones(&self) -> ProviderResult<Vec<Zone>> {
        Err(ProviderError::Unreachable("no answer".into()))
    }
    async fn rules(&self) -> ProviderResult<Vec<FirewallRule>> {
        Err(ProviderError::Unreachable("no answer".into()))
    }
    async fn forwards(&self) -> ProviderResult<Vec<PortForward>> {
        Err(ProviderError::Unreachable("no answer".into()))
    }
}

fn routes_not_known() -> ApplyOutcome {
    ApplyOutcome::Refused {
        refusal: Refusal::RoutesNotKnown,
    }
}

/// The proxy that answers would be closed while the service may stay open
/// through the one that does not.
#[tokio::test]
async fn a_proxy_that_does_not_answer_refuses_an_apply_and_a_firewall_does_not() {
    let mut proxies = lab(true, route(Some(true), None), Arc::default(), false);
    proxies.service.providers.routes.push(Source::new(
        "edge",
        "Edge",
        Arc::new(Silent) as Arc<dyn PublishedRoutes>,
    ));
    for confirm in [false, true] {
        let answer = proxies
            .service
            .apply_reach(&who(Role::Operator), &apply(confirm))
            .await
            .unwrap();
        assert_eq!(answer.outcome, routes_not_known());
        assert!(answer.plan.changes.is_empty(), "no plan was asked for");
    }
    let audited = actions(&proxies.store).await;
    assert!(
        audited.len() == 2 && audited[0].contains("Not every way into this service is known"),
        "{audited:?}"
    );
    assert!(proxies.enforcer.calls.lock().unwrap().is_empty());

    let mut firewall = lab(true, route(Some(true), None), Arc::default(), false);
    firewall.service.providers.firewalls.push(Source::new(
        "gate",
        "Gate",
        Arc::new(Silent) as Arc<dyn Firewall>,
    ));
    let view = firewall.service.security().await;
    assert!(
        view.reach.service("player").unwrap().unknown.iter().any(
            |unknown| matches!(unknown, Unknown::RoutesUnreadable { source, .. } if source == "gate")
        ),
        "the firewall reads as not known"
    );
    let answer = firewall
        .service
        .apply_reach(&who(Role::Operator), &apply(true))
        .await
        .unwrap();
    assert_eq!(answer.outcome, ApplyOutcome::Applied);
}

/// Whoever a rule keeps from seeing a proxy is refused as soon as it leads
/// to the service or does not answer, without being told of it.
#[tokio::test]
async fn a_way_in_the_caller_does_not_see_refuses_an_apply_and_is_not_named() {
    use paapeos_core::access::Subject;
    let leads = || Arc::new(Routes(vec![route(Some(true), None)])) as Arc<dyn PublishedRoutes>;
    let other = || Arc::new(Routes(vec![elsewhere()])) as Arc<dyn PublishedRoutes>;
    let silent = || Arc::new(Silent) as Arc<dyn PublishedRoutes>;
    for (hidden, outcome) in [
        (leads(), routes_not_known()),
        (silent(), routes_not_known()),
        (other(), ApplyOutcome::Applied),
    ] {
        let mut lab = lab(true, route(Some(true), None), Arc::default(), false);
        let providers = &mut lab.service.providers;
        providers.routes.push(Source::new("edge", "Edge", hidden));
        let rules = "[services.player.people]\nbo = \"operate\"\n\
             [services.cluster.people]\nbo = \"operate\"\n\
             [services.edge.people]\nbo = \"none\"\n";
        let house = Arc::new(lab.service.with_access(toml::from_str(rules).unwrap()));
        let bo = Principal {
            name: "bo".into(),
            role: Role::Member,
        };
        let view = house.viewed(&house.visible_to(&Subject::person(&bo)));
        let answer = view.apply_reach(&bo, &apply(true)).await.unwrap();
        assert_eq!(answer.outcome, outcome);
        let said = serde_json::to_string(&(&answer, &*view.security().await)).unwrap();
        assert!(!said.to_lowercase().contains("edge"), "{said}");
        let wrote = !lab.enforcer.calls.lock().unwrap().is_empty();
        assert_eq!(wrote, outcome == ApplyOutcome::Applied);
    }
}

/// A lab with a second source, `edge`, after `cluster`: what it publishes,
/// and its enforcer when it has one.
fn with_edge(lab: &mut Lab, routes: Vec<Route>, enforcer: Option<Arc<Enforcer>>) {
    let providers = &mut lab.service.providers;
    providers.routes.push(Source::new(
        "edge",
        "Edge",
        Arc::new(Routes(routes)) as Arc<dyn PublishedRoutes>,
    ));
    if let Some(enforcer) = enforcer {
        providers.enforcers.push(Source::new(
            "edge",
            "Edge",
            enforcer as Arc<dyn ReachEnforcer>,
        ));
    }
}

/// A route of the cluster that leads to another service.
fn elsewhere() -> Route {
    Route {
        hosts: vec!["wiki.home.example.org".into()],
        ..route(Some(true), None)
    }
}

/// Applying is offered to whom acts on the source that publishes the
/// service: acting on another that can apply is not enough.
#[tokio::test]
async fn applying_is_offered_only_to_whom_acts_on_what_publishes_the_service() {
    use paapeos_core::access::Subject;
    use paapeos_core::presentation::i18n::{I18n, Lang};
    let mut lab = lab(true, elsewhere(), Arc::default(), false);
    let edge = Arc::new(Enforcer::default());
    with_edge(&mut lab, vec![route(Some(true), None)], Some(edge.clone()));
    let rules = "[services.player.people]\nbo = \"operate\"\ndi = \"operate\"\n\
         [services.cluster.people]\nbo = \"operate\"\ndi = \"read\"\n\
         [services.edge.people]\nbo = \"read\"\ndi = \"operate\"\n";
    let house = Arc::new(lab.service.with_access(toml::from_str(rules).unwrap()));
    let i18n = I18n::load().unwrap();
    for (name, applies) in [("bo", false), ("di", true)] {
        let who = Principal {
            name: name.into(),
            role: Role::Viewer,
        };
        let view = house.viewed(&house.visible_to(&Subject::person(&who)));
        let tx = crate::screens::Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: Some(&who),
            asker: &paapeos_core::people::Asker::person(who.clone()),
        };
        let screen = view.security_service_screen("player", &tx).await.unwrap();
        let screen = serde_json::to_string(&screen).unwrap();
        assert!(screen.contains("exposure_declare"), "{name}: {screen}");
        assert_eq!(screen.contains("exposure_apply"), applies, "{name}");
        view.apply_reach(&who, &apply(true)).await.unwrap();
        let wrote = !edge.calls.lock().unwrap().is_empty();
        assert_eq!(wrote, applies, "{name}");
    }
    assert!(lab.enforcer.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_enforcer_of_the_routes_own_source_writes_and_undoes() {
    let pages = Arc::new(Pages::default());
    let mut lab = lab(true, elsewhere(), pages.clone(), false);
    let edge = Arc::new(Enforcer {
        breaks: Some(pages),
        ..Enforcer::default()
    });
    with_edge(&mut lab, vec![route(Some(true), None)], Some(edge.clone()));
    let answer = lab
        .service
        .apply_reach(&who(Role::Operator), &apply(true))
        .await
        .unwrap();
    assert!(
        matches!(answer.outcome, ApplyOutcome::Undone { restored: true, .. }),
        "{answer:?}"
    );
    assert_eq!(*edge.calls.lock().unwrap(), ["apply", "undo"]);
    assert!(lab.enforcer.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn after_a_restart_the_source_that_wrote_a_change_puts_it_back() {
    let mut lab = lab(true, elsewhere(), Arc::default(), false);
    let edge = Arc::new(Enforcer::default());
    edge.unreachable.store(true, Ordering::SeqCst);
    with_edge(&mut lab, vec![route(Some(true), None)], Some(edge.clone()));
    // Neither written whole nor put back: it stays kept, with its source.
    let answer = lab
        .service
        .apply_reach(&who(Role::Operator), &apply(true))
        .await;
    assert!(matches!(
        answer.unwrap().outcome,
        ApplyOutcome::Failed { .. }
    ));

    // Its source is gone from the configuration: no other one is asked.
    let own = lab.service.providers.enforcers.pop().unwrap();
    lab.service.recover_reach().await;
    assert!(lab.enforcer.calls.lock().unwrap().is_empty());
    assert!(lab.store.get(PENDING_KEY).await.unwrap().is_some());
    // Whoever applies the next change is told which source it waits for.
    let next = lab
        .service
        .apply_reach(&who(Role::Operator), &apply(true))
        .await;
    assert!(
        matches!(&next, Err(ExposureError::Refused { reason, .. }) if reason.contains("\"edge\"")),
        "{next:?}"
    );

    lab.service.providers.enforcers.push(own);
    edge.unreachable.store(false, Ordering::SeqCst);
    lab.service.recover_reach().await;
    assert_eq!(*edge.calls.lock().unwrap(), ["apply", "undo", "undo"]);
    assert!(lab.enforcer.calls.lock().unwrap().is_empty());
    assert!(lab.store.get(PENDING_KEY).await.unwrap().is_none());
}

#[tokio::test]
async fn routes_of_two_sources_or_of_one_that_cannot_apply_are_refused() {
    for (first, refusal) in [
        (
            route(Some(true), None),
            Refusal::SeveralSources {
                sources: vec!["cluster".into(), "edge".into()],
            },
        ),
        (
            elsewhere(),
            Refusal::ProxyNotSupported {
                route: "media/player".into(),
            },
        ),
    ] {
        let mut lab = lab(true, first, Arc::default(), false);
        with_edge(&mut lab, vec![route(Some(true), None)], None);
        let answer = lab
            .service
            .apply_reach(&who(Role::Operator), &apply(true))
            .await
            .unwrap();
        assert_eq!(answer.outcome, ApplyOutcome::Refused { refusal });
        assert!(lab.enforcer.calls.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_change_neither_written_whole_nor_put_back_stays_kept() {
    let lab = lab(true, route(Some(true), None), Arc::default(), false);
    let operator = who(Role::Operator);
    lab.enforcer.unreachable.store(true, Ordering::SeqCst);
    let answer = lab.service.apply_reach(&operator, &apply(true)).await;
    let outcome = answer.unwrap().outcome;
    assert!(matches!(outcome, ApplyOutcome::Failed { .. }));
    assert!(lab.store.get(PENDING_KEY).await.unwrap().is_some());

    // Nothing new is written over it while it cannot be put back.
    let refused = lab.service.apply_reach(&operator, &apply(true)).await;
    assert!(refused.is_err());
    assert_eq!(
        *lab.enforcer.calls.lock().unwrap(),
        ["apply", "undo", "undo"]
    );

    // Once the cluster answers, the next one puts it back first.
    lab.enforcer.unreachable.store(false, Ordering::SeqCst);
    let answer = lab.service.apply_reach(&operator, &apply(true)).await;
    assert_eq!(answer.unwrap().outcome, ApplyOutcome::Applied);
    assert_eq!(
        lab.enforcer.calls.lock().unwrap()[3..],
        ["undo".to_string(), "apply".to_string()]
    );
    assert!(lab.store.get(PENDING_KEY).await.unwrap().is_none());
}

#[tokio::test]
async fn one_change_at_a_time() {
    let pages = Arc::new(Pages {
        slow: Some(Duration::from_millis(50)),
        ..Pages::default()
    });
    let lab = lab(true, route(Some(true), None), pages, false);
    let operator = who(Role::Operator);
    let request = apply(true);
    let (one, other) = tokio::join!(
        lab.service.apply_reach(&operator, &request),
        lab.service.apply_reach(&operator, &request),
    );
    assert_eq!(one.unwrap().outcome, ApplyOutcome::Applied);
    assert!(other.is_err(), "the second waits for nobody: it is refused");
    assert_eq!(*lab.enforcer.calls.lock().unwrap(), ["apply"]);
}

#[tokio::test]
async fn declarations_made_at_the_same_time_are_all_kept() {
    let lab = Arc::new(lab(false, route(Some(true), None), Arc::default(), false));
    let home = |n: u64| DeclareRequest {
        service: "player".into(),
        reach: Reach::House,
        reason: format!("{n}"),
        until: None,
        confirm: false,
    };
    let runs = (0..8).map(|n| {
        let lab = lab.clone();
        tokio::spawn(async move {
            lab.service
                .declare_reach(&who(Role::Operator), &home(n))
                .await
                .unwrap()
        })
    });
    for run in runs.collect::<Vec<_>>() {
        run.await.unwrap();
    }
    assert_eq!(lab.service.declarations().await.unwrap().len(), 8);
}

#[tokio::test]
async fn the_public_trust_routes_ask_no_service() {
    let pages = Arc::new(Pages::default());
    let lab = lab(false, route(Some(true), None), pages.clone(), false);
    assert!(lab.service.house_authority().await.is_none());
    assert_eq!(pages.asked.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_service_that_is_not_http_is_not_asked_for_a_page() {
    let pages = Arc::new(Pages::default());
    let mut part = SecurityPart::new(Settings::default());
    part.prober = Some(pages.clone());
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(500))
        .with_services(vec![ServiceInfo {
            place: None,
            id: "family".into(),
            name: "Family".into(),
            adapter: "smb".into(),
            capabilities: vec![],
            modules: vec![],
            url: Some("smb://192.0.2.40/family".into()),
            runs_on: None,
            health_url: None,
            url_is_page: true,
        }])
        .with_security(part);
    let _ = service.security().await;
    assert_eq!(pages.asked.load(Ordering::SeqCst), 0);
}

/// Asking every service takes seconds. The last reading is shown at once with
/// its age, and read again behind it; a change leaves none to show.
#[tokio::test]
async fn an_old_reading_is_shown_at_once_with_its_age_and_read_again_behind_it() {
    use paapeos_core::model::Module;
    use paapeos_core::presentation::i18n::{I18n, Lang};
    const SLOW: Duration = Duration::from_millis(300);

    let pages = Arc::new(Pages {
        sign_in: true,
        slow: Some(SLOW),
        ..Pages::default()
    });
    let route = route(Some(true), Some(true));
    let service = Arc::new(lab(false, route, pages.clone(), false).service);
    let i18n = I18n::load().unwrap();
    let tx = crate::screens::Texts {
        i18n: &i18n,
        lang: Lang::En,
        site: "lab",
        adapters: &[],
        caller: None,
        asker: &paapeos_core::people::NOBODY,
    };
    let shown = || async {
        let from = Instant::now();
        let screen = service.screen(Module::Security, &tx).await;
        (from.elapsed(), serde_json::to_string(&screen).unwrap())
    };
    const AGE: &str = "Read 5 min ago, and being read again.";

    // Nothing was read yet: whoever comes first waits for it.
    assert_eq!(service.read_security_again(), None);
    let (took, screen) = shown().await;
    assert!(took >= SLOW && !screen.contains("being read again"));
    let (took, _) = shown().await;
    assert!(took < SLOW, "a fresh reading is shown at once: {took:?}");
    assert_eq!(service.read_security_again(), None, "it is a fresh one");
    assert_eq!(pages.asked.load(Ordering::SeqCst), 1);

    // Five minutes later.
    let view = service.security().await;
    let then = Instant::now()
        .checked_sub(Duration::from_secs(300))
        .expect("the clock goes that far back");
    service.security.cache.store(then, view);
    assert_eq!(service.read_security_again(), Some(300));
    let (took, screen) = shown().await;
    assert!(took < SLOW, "nobody waits for the next reading: {took:?}");
    assert!(screen.contains(AGE), "{screen}");
    let one = service
        .security_service_screen("player", &tx)
        .await
        .unwrap();
    assert!(serde_json::to_string(&one).unwrap().contains(AGE));
    // Whoever is not told an age is never given an old one, not even while it
    // is being read again.
    let given = service.security().await;
    let (at, kept) = service.security.cache.peek_at(None).unwrap();
    assert!(at.elapsed() < Duration::from_secs(30) && Arc::ptr_eq(&given, &kept));
    let started = Instant::now();
    while service.read_security_again().is_some() {
        assert!(started.elapsed() < Duration::from_secs(20), "never read");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!shown().await.1.contains("being read again"));
    assert_eq!(pages.asked.load(Ordering::SeqCst), 2, "one reading for all");

    // What was changed is never shown as it was.
    service.security.cache.clear();
    assert!(shown().await.0 >= SLOW);
}

/// The home says no age of what it shows. It is given a reading of the last
/// two minutes, read again behind it, and never an older one.
#[tokio::test]
async fn where_no_age_is_said_an_old_reading_is_not_shown() {
    use paapeos_core::model::Module;
    use paapeos_core::presentation::i18n::{I18n, Lang};

    let pages = Arc::new(Pages {
        sign_in: true,
        ..Pages::default()
    });
    let route = route(Some(true), Some(true));
    let service = Arc::new(lab(false, route, pages.clone(), false).service);
    let i18n = I18n::load().unwrap();
    let tx = crate::screens::Texts {
        i18n: &i18n,
        lang: Lang::En,
        site: "lab",
        adapters: &[],
        caller: None,
        asker: &paapeos_core::people::NOBODY,
    };
    let glance = || async {
        let screen = service.screen_at_a_glance(Module::Security, &tx).await;
        screen.map(|screen| serde_json::to_string(&screen).unwrap())
    };
    // Makes the last reading so many seconds old.
    let aged = |seconds: u64| {
        let (_, view) = service.security.cache.peek_at(None).unwrap();
        let then = Instant::now()
            .checked_sub(Duration::from_secs(seconds))
            .expect("the clock goes that far back");
        service.security.cache.store(then, view);
    };
    let read_again = || async {
        let started = Instant::now();
        while service.read_security_again().is_some() {
            assert!(started.elapsed() < Duration::from_secs(20), "never read");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let asked = || pages.asked.load(Ordering::SeqCst);

    // Nothing was read yet: it is read, and shown.
    assert!(glance().await.is_some());
    assert_eq!(asked(), 1);
    assert!(glance().await.is_some());
    assert_eq!(asked(), 1, "a fresh one is not read again");

    // A minute old: what the home showed until now, read again behind it.
    aged(60);
    assert!(glance().await.is_some());
    read_again().await;
    assert_eq!(asked(), 2);

    // Older than two minutes: nothing, until it was read again.
    aged(200);
    assert_eq!(glance().await, None);
    read_again().await;
    assert_eq!(asked(), 3);
    assert!(glance().await.is_some());

    // Another place has no reading that grows old: it is always shown.
    aged(200);
    assert!(service
        .screen_at_a_glance(Module::Overview, &tx)
        .await
        .is_some());
}

/// Signs by putting a mark before the profile, or cannot.
struct Marks(bool);

#[async_trait]
impl ProfileSigner for Marks {
    async fn sign(
        &self,
        profile: &[u8],
        _: u64,
    ) -> ProviderResult<paapeos_core::exposure::certs::SignedProfile> {
        if !self.0 {
            return Err(paapeos_core::ports::ProviderError::Invalid(
                "/etc/paapeos/profile.pem: it has ended".into(),
            ));
        }
        Ok(paapeos_core::exposure::certs::SignedProfile {
            bytes: [b"signed:", profile].concat(),
            by: paapeos_core::exposure::certs::SignedBy {
                subject: "CN=home.example.org".into(),
                issuer: "CN=A public authority".into(),
                not_after: Some(1_800_000_000),
            },
        })
    }
}

/// Counts the signatures it makes, each a little slow.
#[derive(Default)]
struct Counts {
    made: std::sync::atomic::AtomicUsize,
    fails: AtomicBool,
    ends: Option<u64>,
}

#[async_trait]
impl ProfileSigner for Counts {
    async fn sign(
        &self,
        profile: &[u8],
        now: u64,
    ) -> ProviderResult<paapeos_core::exposure::certs::SignedProfile> {
        let count = self.made.fetch_add(1, Ordering::SeqCst) + 1;
        tokio::time::sleep(Duration::from_millis(5)).await;
        let mut signed = Marks(!self.fails.load(Ordering::SeqCst))
            .sign(profile, now)
            .await?;
        signed.bytes.extend(format!(":{count}").into_bytes());
        signed.by.not_after = self.ends;
        Ok(signed)
    }
}

fn signs(signer: &Arc<Counts>) -> Service {
    let mut part = SecurityPart::new(Settings::default());
    part.profile_signer = Some(signer.clone() as Arc<dyn ProfileSigner>);
    Service::new(Providers::default(), Vec::new(), Duration::from_millis(500)).with_security(part)
}

#[tokio::test]
async fn the_profile_is_signed_once_an_hour_however_many_ask() {
    let signer = Arc::new(Counts::default());
    let service = Arc::new(signs(&signer));
    let made = || signer.made.load(Ordering::SeqCst);
    // At once, and through the view of whoever a rule restricts.
    let nobody = service
        .viewed(&service.visible_to(&paapeos_core::access::Subject::person(&who(Role::Member))));
    let ask = |n: usize| {
        let service = if n.is_multiple_of(2) {
            &service
        } else {
            &nobody
        };
        service.signed_profile_at("profile".into(), 1_000)
    };
    for served in futures::future::join_all((0..100).map(ask)).await {
        assert_eq!(served, b"signed:profile:1");
    }
    assert_eq!(made(), 1);
    let at = |text: &str, now| service.signed_profile_at(text.into(), now);
    assert_eq!(at("profile", 1_000 + 3_599).await, b"signed:profile:1");
    // Another authority is another profile; an hour later it is made again.
    assert_eq!(at("other", 1_001).await, b"signed:other:2");
    assert_eq!(at("other", 1_001 + 3_600).await, b"signed:other:3");
    assert_eq!(made(), 3);
}

#[tokio::test]
async fn a_signed_profile_is_not_served_past_its_certificate() {
    let signer = Arc::new(Counts {
        ends: Some(1_010),
        ..Counts::default()
    });
    let service = signs(&signer);
    let at = |now| service.signed_profile_at("profile".into(), now);
    assert_eq!(at(1_000).await, b"signed:profile:1");
    assert_eq!(at(1_009).await, b"signed:profile:1");
    assert_eq!(at(1_010).await, b"signed:profile:2");
}

#[tokio::test]
async fn a_profile_that_was_not_signed_is_tried_again_after_a_minute() {
    let signer = Arc::new(Counts::default());
    signer.fails.store(true, Ordering::SeqCst);
    let service = signs(&signer);
    let at = |now| service.signed_profile_at("profile".into(), now);
    for now in [1_000, 1_001, 1_059] {
        assert_eq!(at(now).await, b"profile");
    }
    // A line in the log for each try, and one try in the minute.
    assert_eq!(signer.made.load(Ordering::SeqCst), 1);
    signer.fails.store(false, Ordering::SeqCst);
    assert_eq!(at(1_060).await, b"signed:profile:2");
}

#[tokio::test]
async fn a_profile_that_cannot_be_signed_is_served_as_it_is_and_the_screen_says_why() {
    use crate::screens::security::{certificate_blocks, trust};
    use paapeos_core::presentation::i18n::{I18n, Lang};

    let i18n = I18n::load().unwrap();
    let tx = crate::screens::Texts {
        i18n: &i18n,
        lang: Lang::En,
        site: "lab",
        adapters: &[],
        caller: None,
        asker: &paapeos_core::people::NOBODY,
    };
    for signer in [None, Some(true), Some(false)] {
        let mut part = SecurityPart::new(Settings::default());
        part.profile_signer = signer.map(|works| Arc::new(Marks(works)) as Arc<dyn ProfileSigner>);
        let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(500))
            .with_security(part);
        let served = service.signed_profile("profile".into()).await;
        let expected: &[u8] = if signer == Some(true) {
            b"signed:profile"
        } else {
            b"profile"
        };
        assert_eq!(served, expected);

        let mut certificates = service.security().await.certificates.clone();
        let shown = serde_json::to_string(&certificate_blocks(&tx, &certificates, 0)).unwrap();
        assert_eq!(
            shown.contains("CN=A public authority"),
            signer == Some(true)
        );
        assert_eq!(shown.contains("it has ended"), signer == Some(false));
        assert_eq!(
            shown.contains(&tx.t("security.profile_failed")),
            signer == Some(false)
        );

        // Anyone may read this one: whether it is signed, not why it is not.
        certificates.authority = Some(Authority {
            subject: "CN=House".into(),
            fingerprint: "AB:CD".into(),
            not_after: None,
            constraints: None,
            pem: String::new(),
        });
        let shown = serde_json::to_string(&trust(&tx, &certificates, None)).unwrap();
        assert_eq!(shown.contains("CN=home.example.org"), signer == Some(true));
        assert_eq!(
            shown.contains(&tx.t("trust.profile_unsigned")),
            signer != Some(true)
        );
        assert!(shown.contains(&tx.t("trust.profile_compare")));
        assert!(!shown.contains("/etc/paapeos"));
    }
}
