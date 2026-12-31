use super::*;
use paapeos_core::apps::{AppRecord, AppState, Grants, InstalledApp, LocalId, Manifest, Severity};
use paapeos_core::model::{Audience, Health, Principal, Role};
use paapeos_core::ports::ManualClock;
use paapeos_store::MemoryStore;
use std::time::Duration;
use tokio::sync::Notify;

fn task(n: u64) -> EventKind {
    EventKind::TaskFinished {
        task: n,
        state: "succeeded".into(),
    }
}

async fn bus(store: &Arc<MemoryStore>, retention: u64, capacity: usize) -> Arc<Bus> {
    Arc::new(
        Bus::new(
            store.clone(),
            Arc::new(ManualClock::new(1000)),
            retention,
            capacity,
        )
        .await
        .unwrap(),
    )
}

#[tokio::test]
async fn subscribers_read_every_event_in_order_at_their_own_pace() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 1000, 4).await;
    let mut fast = bus.subscribe(0);
    for n in 1..=5 {
        bus.publish(task(n)).await.unwrap();
    }
    // A subscriber that joins late, from its cursor, still sees everything.
    let mut late = bus.subscribe(2);
    let page = fast.next(100).await.unwrap().unwrap();
    assert_eq!(
        page.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [1, 2, 3, 4, 5]
    );
    let page = late.next(2).await.unwrap().unwrap();
    assert_eq!(
        page.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [3, 4]
    );
    let page = late.next(2).await.unwrap().unwrap();
    assert_eq!(page.events.iter().map(|e| e.seq).collect::<Vec<_>>(), [5]);
    assert_eq!(late.cursor(), 5);
    // Nothing new: next waits until something is published.
    let waiting = tokio::time::timeout(Duration::from_millis(50), fast.next(10)).await;
    assert!(waiting.is_err());
    bus.publish(task(6)).await.unwrap();
    let page = fast.next(10).await.unwrap().unwrap();
    assert_eq!(page.events[0].seq, 6);
    assert_eq!(bus.last(), 6);
}

#[tokio::test]
async fn a_subscriber_behind_the_retention_is_told_how_many_it_missed() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 3, 4).await;
    let mut slow = bus.subscribe(0);
    for n in 1..=10 {
        bus.publish(task(n)).await.unwrap();
    }
    let page = slow.next(100).await.unwrap().unwrap();
    assert_eq!(page.missed, 7);
    assert_eq!(
        page.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [8, 9, 10]
    );
}

/// A log whose appends wait for a gate, to see publishers wait.
struct GatedLog {
    inner: MemoryStore,
    gate: Notify,
    appending: AtomicU64,
}

#[async_trait]
impl EventLog for GatedLog {
    async fn append(&self, kind: EventKind, unix: u64, retention: u64) -> ProviderResult<Event> {
        self.appending.fetch_add(1, Ordering::SeqCst);
        self.gate.notified().await;
        self.inner.append(kind, unix, retention).await
    }
    async fn read(&self, after: u64, limit: usize) -> ProviderResult<EventPage> {
        self.inner.read(after, limit).await
    }
    async fn last(&self) -> ProviderResult<u64> {
        self.inner.last().await
    }
}

#[tokio::test]
async fn publishers_wait_when_the_bus_is_full() {
    let log = Arc::new(GatedLog {
        inner: MemoryStore::default(),
        gate: Notify::new(),
        appending: AtomicU64::new(0),
    });
    let bus = Arc::new(
        Bus::new(log.clone(), Arc::new(ManualClock::new(1)), 100, 1)
            .await
            .unwrap(),
    );
    let first = tokio::spawn({
        let bus = bus.clone();
        async move { bus.publish(task(1)).await }
    });
    let second = tokio::spawn({
        let bus = bus.clone();
        async move { bus.publish(task(2)).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        log.appending.load(Ordering::SeqCst),
        1,
        "the second publisher waits for a place instead of queueing"
    );
    log.gate.notify_one();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(log.appending.load(Ordering::SeqCst), 2);
    log.gate.notify_one();
    assert_eq!(first.await.unwrap().unwrap().seq, 1);
    assert_eq!(second.await.unwrap().unwrap().seq, 2);
}

struct BrokenLog;

#[async_trait]
impl EventLog for BrokenLog {
    async fn append(&self, _: EventKind, _: u64, _: u64) -> ProviderResult<Event> {
        Err(ProviderError::Unreachable("state store: disk full".into()))
    }
    async fn read(&self, after: u64, _: usize) -> ProviderResult<EventPage> {
        Ok(EventPage {
            events: Vec::new(),
            next: after,
            missed: 0,
        })
    }
    async fn last(&self) -> ProviderResult<u64> {
        Ok(0)
    }
}

#[tokio::test]
async fn a_publish_the_log_refuses_is_an_error_and_moves_nothing() {
    let bus = Bus::new(Arc::new(BrokenLog), Arc::new(ManualClock::new(1)), 100, 2)
        .await
        .unwrap();
    assert!(bus.publish(task(1)).await.is_err());
    assert_eq!(bus.failures(), 1);
    assert_eq!(bus.last(), 0);
}

const APP: &str = "manifest_version = 1\n[app]\nid = \"finance\"\nversion = \"1.0.0\"\nname = \"Finance\"\nsection = \"apps\"\nicon = \"apps\"\nlevels = [\"shortcut\", \"notifications\"]\n[entry]\nkind = \"http\"\nprotocol = \"paapeos-app/1\"\n[permissions]\nnotify = true\n[[events]]\nid = \"bill_due\"\ntitle = \"Bill due\"\nseverity = \"warning\"\nnotify = \"opt_in\"\n[[events]]\nid = \"quiet\"\ntitle = \"Quiet\"\nseverity = \"info\"\n";

fn installed(notify: bool, state: AppState) -> AppRecord {
    AppRecord {
        app: InstalledApp {
            manifest: Manifest::from_toml(APP).unwrap(),
            state,
            grants: Grants {
                notify,
                ..Grants::default()
            },
            ungranted: Vec::new(),
            endpoint: Some("http://192.0.2.40:8080".into()),
            service: None,
            installed_by: "owner".into(),
            installed_at: 1,
            updated_at: 1,
            revision: 1,
            health: None,
            events_cursor: None,
            origin: None,
        },
        secret: "s".into(),
    }
}

fn app_event(id: &str) -> EventKind {
    EventKind::AppEvent {
        app: AppId::new("finance").unwrap(),
        event: LocalId::new(id).unwrap(),
        key: "electricity".into(),
        text: "Electricity is due.".into(),
        severity: Severity::Warning,
        resolved: false,
        url: None,
    }
}

async fn unread_ids(notifier: &Notifier, user: &str) -> Vec<u64> {
    notifier
        .list(user, true, 100)
        .await
        .unwrap()
        .0
        .iter()
        .map(|n| n.id)
        .collect()
}

#[tokio::test]
async fn people_get_only_the_topics_they_asked_for() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 1000, 4).await;
    let notifier = Notifier::new(bus.clone(), store.clone(), Some(store.clone()));
    notifier.subscribe("ana", vec![Topic::Tasks]).await.unwrap();
    notifier.subscribe("bo", vec![Topic::Health]).await.unwrap();
    bus.publish(task(1)).await.unwrap();
    bus.publish(EventKind::HealthChanged {
        subject: "metrics".into(),
        from: Health::Up,
        to: Health::Down,
    })
    .await
    .unwrap();
    assert_eq!(notifier.catch_up().await.unwrap(), 2);
    assert_eq!(unread_ids(&notifier, "ana").await, [1]);
    assert_eq!(unread_ids(&notifier, "bo").await, [2]);
    assert!(unread_ids(&notifier, "nobody").await.is_empty());
    // Catching up again delivers nothing twice.
    assert_eq!(notifier.catch_up().await.unwrap(), 0);
    assert_eq!(notifier.list("ana", false, 10).await.unwrap().1, 1);
    assert_eq!(notifier.mark_read("ana", None).await.unwrap(), 1);
    assert_eq!(notifier.list("ana", false, 10).await.unwrap().1, 0);
}

#[tokio::test]
async fn an_app_notifies_only_when_granted_enabled_and_declared_opt_in() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 1000, 4).await;
    let notifier = Notifier::new(bus.clone(), store.clone(), Some(store.clone()));
    let topic = Topic::App(AppId::new("finance").unwrap());
    notifier.subscribe("ana", vec![topic]).await.unwrap();
    // Not installed: nothing.
    bus.publish(app_event("bill_due")).await.unwrap();
    // Installed without the grant: nothing.
    store
        .put_app(installed(false, AppState::Enabled), None)
        .await
        .unwrap();
    bus.publish(app_event("bill_due")).await.unwrap();
    notifier.catch_up().await.unwrap();
    assert!(unread_ids(&notifier, "ana").await.is_empty());
    // Granted and enabled: an opt-in event notifies, an `off` one does not.
    let mut granted = installed(true, AppState::Enabled);
    granted.app.revision = 2;
    store.put_app(granted, Some(1)).await.unwrap();
    bus.publish(app_event("bill_due")).await.unwrap();
    bus.publish(app_event("quiet")).await.unwrap();
    notifier.catch_up().await.unwrap();
    assert_eq!(unread_ids(&notifier, "ana").await, [3]);
    // Disabled: nothing again.
    let mut disabled = installed(true, AppState::Disabled);
    disabled.app.revision = 3;
    store.put_app(disabled, Some(2)).await.unwrap();
    bus.publish(app_event("bill_due")).await.unwrap();
    notifier.catch_up().await.unwrap();
    assert_eq!(unread_ids(&notifier, "ana").await, [3]);
}

#[tokio::test]
async fn the_running_centre_delivers_as_events_come() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 1000, 4).await;
    let notifier = Arc::new(Notifier::new(bus.clone(), store.clone(), None));
    notifier.subscribe("ana", vec![Topic::Tasks]).await.unwrap();
    let running = tokio::spawn(notifier.clone().run(Duration::from_millis(10)));
    bus.publish(task(1)).await.unwrap();
    bus.publish(task(2)).await.unwrap();
    for _ in 0..100 {
        if notifier.list("ana", true, 10).await.unwrap().1 == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(unread_ids(&notifier, "ana").await, [2, 1]);
    running.abort();
}

#[tokio::test]
async fn subscriptions_are_bounded_and_unique() {
    let store = Arc::new(MemoryStore::default());
    let notifier = Notifier::new(bus(&store, 100, 1).await, store.clone(), None);
    let twice = notifier
        .subscribe("ana", vec![Topic::Tasks, Topic::Tasks])
        .await
        .unwrap_err();
    assert!(matches!(twice, SubscriptionError::Invalid(_)));
    let many: Vec<Topic> = (0..=SUBSCRIPTIONS_MAX)
        .map(|n| Topic::App(AppId::new(&format!("app-{n}")).unwrap()))
        .collect();
    assert!(notifier.subscribe("ana", many).await.is_err());
    assert!(notifier.subscriptions("ana").await.unwrap().is_empty());
}

#[tokio::test]
async fn recycled_names_inherit_no_admission_notice_or_subscription() {
    let store = Arc::new(MemoryStore::default());
    let notifier = Notifier::new(bus(&store, 100, 1).await, store.clone(), None);
    let notice = |who: &str| EventKind::DeviceAdmitted {
        approval: None,
        person: None,
        subject: "Device admitted".into(),
        text: format!("A device was admitted for {who}"),
        by: "operator".into(),
        device: "browser".into(),
        from: "phone".into(),
    };
    notifier
        .device_admitted("ana", 0, notice("old"), 1)
        .await
        .unwrap();
    notifier.subscribe("ana", vec![Topic::Tasks]).await.unwrap();
    let replacement = paapeos_core::roster::state_key("ana", 2);
    assert!(notifier
        .list(&replacement, false, 10)
        .await
        .unwrap()
        .0
        .is_empty());
    assert!(notifier
        .subscriptions(&replacement)
        .await
        .unwrap()
        .is_empty());

    notifier
        .device_admitted("ana", 2, notice("new"), 2)
        .await
        .unwrap();
    notifier
        .subscribe(&replacement, vec![Topic::Health])
        .await
        .unwrap();
    assert_eq!(
        notifier
            .list(&replacement, false, 10)
            .await
            .unwrap()
            .0
            .len(),
        1
    );
    assert_eq!(
        notifier.subscriptions(&replacement).await.unwrap(),
        [Topic::Health]
    );
    assert_eq!(notifier.list("ana", false, 10).await.unwrap().0.len(), 1);
    assert_eq!(notifier.subscriptions("ana").await.unwrap(), [Topic::Tasks]);
}

#[tokio::test]
async fn a_cursor_past_the_end_of_the_log_hears_what_comes_next() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 1000, 4).await;
    // A client that saw event 500 of a log that started again empty.
    let mut ahead = bus.subscribe(500);
    for n in 1..=3 {
        bus.publish(task(n)).await.unwrap();
    }
    let page = tokio::time::timeout(Duration::from_secs(2), ahead.next(10))
        .await
        .expect("the events come")
        .unwrap()
        .unwrap();
    assert_eq!(
        page.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [1, 2, 3]
    );
}

fn down(subject: &str) -> EventKind {
    EventKind::HealthChanged {
        subject: subject.into(),
        from: Health::Up,
        to: Health::Down,
    }
}

fn ran(actor: &str) -> EventKind {
    EventKind::ActionRan {
        action: "workload.restart".into(),
        target: "cluster/web/diary".into(),
        actor: actor.into(),
        outcome: paapeos_core::model::AuditOutcome::Succeeded,
    }
}

fn who(name: &str, role: Role) -> Principal {
    Principal {
        name: name.into(),
        role,
    }
}

/// A centre for a house of `ana` and `bo`, who read, and `ops`.
async fn house(store: &Arc<MemoryStore>, bus: &Arc<Bus>, rules: &str) -> Notifier {
    let people = [
        ("ana", Role::Viewer),
        ("bo", Role::Viewer),
        ("ops", Role::Operator),
        ("kid", Role::Member),
    ];
    let roster = Roster::of_tokens(people.map(|(name, role)| (name.to_string(), role)));
    let notifier = Notifier::new(bus.clone(), store.clone(), Some(store.clone()))
        .with_roster(Arc::new(RwLock::new(roster)));
    notifier.set_access(toml::from_str(rules).unwrap());
    notifier
}

const DIARY: &str = "[services.diary.people]\nana = \"discover\"\n";

#[tokio::test]
async fn only_who_is_granted_a_service_is_told_of_its_health() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 1000, 4).await;
    let notifier = house(&store, &bus, DIARY).await;
    // `guest` signs in with the identity provider: no roster names them.
    // `ana#7` is what is left of an `ana` who is no longer that person.
    let everyone = ["ana", "bo", "ops", "kid", "guest", "ana#7"];
    for name in everyone {
        notifier.subscribe(name, vec![Topic::Health]).await.unwrap();
    }
    bus.publish(down("diary")).await.unwrap();
    bus.publish(down("wiki")).await.unwrap();
    notifier.catch_up().await.unwrap();
    for (name, told) in [
        ("ana", vec![2, 1]),
        ("bo", vec![2]),
        ("ops", vec![2]),
        // A member reads no service without a rule that names them.
        ("kid", vec![]),
        ("guest", vec![2]),
        ("ana#7", vec![2]),
    ] {
        assert_eq!(unread_ids(&notifier, name).await, told, "{name}");
    }
    // The household is not enough for who is not known to be of it; their
    // own name is.
    notifier.set_access(
        toml::from_str(
            "[services.diary]\nhousehold = \"read\"\n[services.wiki.people]\nguest = \"read\"\n",
        )
        .unwrap(),
    );
    bus.publish(down("diary")).await.unwrap();
    bus.publish(down("wiki")).await.unwrap();
    notifier.catch_up().await.unwrap();
    assert_eq!(unread_ids(&notifier, "kid").await, [3]);
    assert_eq!(unread_ids(&notifier, "guest").await, [4, 2]);
    assert_eq!(unread_ids(&notifier, "ana#7").await, [2]);
}

#[tokio::test]
async fn an_action_is_told_to_its_actor_and_to_who_has_nothing_hidden() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 1000, 4).await;
    let notifier = house(&store, &bus, "").await;
    for name in ["ana", "bo", "ops", "guest"] {
        notifier
            .subscribe(name, vec![Topic::Actions])
            .await
            .unwrap();
    }
    // Without rules, everyone who asked for it.
    bus.publish(ran("bo")).await.unwrap();
    notifier.catch_up().await.unwrap();
    notifier.set_access(toml::from_str("[services.diary.people]\nana = \"operate\"\n").unwrap());
    bus.publish(ran("ana")).await.unwrap();
    bus.publish(ran("bo")).await.unwrap();
    notifier.catch_up().await.unwrap();
    assert_eq!(unread_ids(&notifier, "ana").await, [3, 2, 1]);
    assert_eq!(unread_ids(&notifier, "bo").await, [3, 1]);
    assert_eq!(unread_ids(&notifier, "ops").await, [1]);
    assert_eq!(unread_ids(&notifier, "guest").await, [1]);
}

#[tokio::test]
async fn a_device_that_moved_is_told_to_who_reads_the_lab_and_to_no_member() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 1000, 4).await;
    let notifier = house(&store, &bus, "").await;
    for name in ["ana", "ops", "kid"] {
        notifier
            .subscribe(name, vec![Topic::Attention])
            .await
            .unwrap();
    }
    // It names devices by what they announce, which may be a person's name.
    let moved = EventKind::DeviceMoved {
        device: "Upstairs".into(),
        from: vec!["alfa".into()],
        to: vec!["desk".into()],
    };
    bus.publish(moved.clone()).await.unwrap();
    notifier.catch_up().await.unwrap();
    assert_eq!(unread_ids(&notifier, "ana").await, [1]);
    assert_eq!(unread_ids(&notifier, "ops").await, [1]);
    assert!(unread_ids(&notifier, "kid").await.is_empty());
    // Nor to one from whom a service is kept: no rule says who may know of
    // a device that no service answers for.
    notifier.set_access(toml::from_str("[services.diary.people]\nbo = \"read\"\n").unwrap());
    bus.publish(moved).await.unwrap();
    notifier.catch_up().await.unwrap();
    assert_eq!(unread_ids(&notifier, "ana").await, [1]);
}

#[tokio::test]
async fn what_was_delivered_or_logged_is_read_by_the_rules_of_now() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 1000, 4).await;
    let notifier = house(&store, &bus, "").await;
    store
        .put_app(installed(true, AppState::Enabled), None)
        .await
        .unwrap();
    let finance = Topic::App(AppId::new("finance").unwrap());
    notifier
        .subscribe("bo", vec![Topic::Health, finance])
        .await
        .unwrap();
    for event in [
        down("diary"),
        down("app:finance"),
        app_event("bill_due"),
        down("wiki"),
    ] {
        bus.publish(event).await.unwrap();
    }
    notifier.catch_up().await.unwrap();
    let bo = who("bo", Role::Viewer);
    let bo = Subject::person(&bo);
    let read = |rules: &'static str| {
        let (notifier, bo) = (&notifier, &bo);
        async move {
            notifier.set_access(toml::from_str(rules).unwrap());
            let (list, unread) = notifier
                .list_for(bo, "bo", false, 10, &[], 0)
                .await
                .unwrap();
            let mut ids: Vec<u64> = list.iter().map(|one| one.id).collect();
            ids.reverse();
            assert_eq!(unread, ids.len() as u64);
            let page = notifier.read(bo, 0, 10).await.unwrap();
            assert_eq!(page.next, 4, "a page moves past what it leaves out");
            assert_eq!(page.events.iter().map(|e| e.seq).collect::<Vec<_>>(), ids);
            ids
        }
    };
    assert_eq!(read("").await, [1, 2, 3, 4]);
    assert_eq!(read(DIARY).await, [2, 3, 4]);
    // Knowing an app is there is not reading what it says.
    assert_eq!(
        read("[apps.finance]\nhousehold = \"discover\"\n").await,
        [1, 2, 4]
    );
    assert_eq!(read("[apps.finance]\n").await, [1, 4]);
    let (one, unread) = notifier.list_for(&bo, "bo", true, 1, &[], 0).await.unwrap();
    assert_eq!((one.len(), unread), (1, 2));
}

/// `finance`, seen by who is in `audience`.
fn installed_for(audience: Audience) -> AppRecord {
    let mut record = installed(true, AppState::Enabled);
    record.app.manifest.app.audience = audience;
    record
}

/// What `name` reads in the log, and in their notification centre.
async fn told(notifier: &Notifier, name: &str, role: Role) -> (Vec<u64>, Vec<u64>) {
    let who = who(name, role);
    let subject = Subject::person(&who);
    let page = notifier.read(&subject, 0, 100).await.unwrap();
    let (list, _) = notifier
        .list_for(&subject, name, false, 100, &[], 0)
        .await
        .unwrap();
    let mut notices: Vec<u64> = list.iter().map(|one| one.id).collect();
    notices.reverse();
    (page.events.iter().map(|e| e.seq).collect(), notices)
}

#[tokio::test]
async fn an_app_that_is_gone_is_told_only_to_operators() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 1000, 4).await;
    let notifier = house(&store, &bus, "").await;
    // The roster does not know `guest`.
    for name in ["bo", "ops", "guest"] {
        let topics = vec![Topic::Health, Topic::Apps];
        notifier.subscribe(name, topics).await.unwrap();
    }
    let app = installed_for(Audience::Operator);
    let (id, revision) = (app.app.manifest.app.id.clone(), app.app.revision);
    store.put_app(app, None).await.unwrap();
    bus.publish(down("app:finance")).await.unwrap();
    notifier.catch_up().await.unwrap();
    assert!(store.remove_app(&id, revision).await.unwrap());
    let actor = "ops".to_string();
    bus.publish(EventKind::AppRemoved { app: id, actor })
        .await
        .unwrap();
    notifier.catch_up().await.unwrap();

    let all = (vec![1, 2], vec![1, 2]);
    assert_eq!(told(&notifier, "ops", Role::Operator).await, all);
    let nothing = (Vec::new(), Vec::new());
    assert_eq!(told(&notifier, "bo", Role::Viewer).await, nothing);
    // Sent while it was installed; its removal is not.
    assert_eq!(unread_ids(&notifier, "guest").await, [1]);

    // A rule that still names it decides, as before.
    notifier.set_access(toml::from_str("[apps.finance.people]\nbo = \"discover\"\n").unwrap());
    assert_eq!(told(&notifier, "bo", Role::Viewer).await.0, [1, 2]);
    assert!(told(&notifier, "ops", Role::Operator).await.0.is_empty());
}

#[tokio::test]
async fn an_app_that_is_installed_is_told_to_its_audience() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 1000, 4).await;
    let notifier = house(&store, &bus, "").await;
    for name in ["bo", "kid", "guest"] {
        let topics = vec![Topic::Health];
        notifier.subscribe(name, topics).await.unwrap();
    }
    let app = installed_for(Audience::Viewer);
    store.put_app(app, None).await.unwrap();
    bus.publish(down("app:finance")).await.unwrap();
    notifier.catch_up().await.unwrap();
    let both = (vec![1], vec![1]);
    assert_eq!(told(&notifier, "bo", Role::Viewer).await, both);
    assert_eq!(unread_ids(&notifier, "guest").await, [1]);
    assert!(unread_ids(&notifier, "kid").await.is_empty());
}

#[tokio::test]
async fn what_needs_attention_is_told_to_who_reads_its_source() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 1000, 4).await;
    let rules = "[services.diary.people]\nana = \"discover\"\n\
                 [services.nas.people]\nana = \"read\"\n";
    let notifier = house(&store, &bus, rules).await;
    let everyone = ["ana", "bo", "kid", "guest"];
    for name in everyone {
        notifier
            .subscribe(name, vec![Topic::Attention])
            .await
            .unwrap();
    }
    let attention = |source: Option<&str>| EventKind::AttentionChanged {
        key: "storage-nas-sdb".into(),
        what: paapeos_core::api::AttentionKind::Storage,
        severity: Health::Down,
        title: "nas · sdb".into(),
        detail: String::new(),
        module: paapeos_core::model::Module::Storage,
        source: source.map(str::to_string),
        over: false,
        since: None,
        about: None,
    };
    for source in [Some("diary"), Some("nas"), Some("wiki"), None] {
        bus.publish(attention(source)).await.unwrap();
    }
    notifier.catch_up().await.unwrap();
    // Knowing that a service is there is not reading it, and what no one
    // source reports is for who has nothing hidden.
    assert_eq!(unread_ids(&notifier, "ana").await, [3, 2]);
    assert_eq!(unread_ids(&notifier, "bo").await, [3]);
    assert_eq!(unread_ids(&notifier, "guest").await, [3]);
    assert!(unread_ids(&notifier, "kid").await.is_empty());
    let bo = who("bo", Role::Viewer);
    let page = notifier.read(&Subject::person(&bo), 0, 10).await.unwrap();
    assert_eq!(page.events.iter().map(|e| e.seq).collect::<Vec<_>>(), [3]);
    notifier.set_access(AccessPolicy::default());
    bus.publish(attention(None)).await.unwrap();
    notifier.catch_up().await.unwrap();
    assert_eq!(unread_ids(&notifier, "bo").await, [5, 3]);
}

/// A certificate says the hosts it is for, and one of them may be the host of
/// an application that is hidden from the reader of its issuer.
#[tokio::test]
async fn a_certificate_is_told_only_to_who_has_nothing_hidden() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 1000, 4).await;
    let rules = "[services.diary.people]\nana = \"read\"\nbo = \"discover\"\n";
    let notifier = house(&store, &bus, rules).await;
    for name in ["ana", "bo"] {
        let topics = vec![Topic::Attention];
        notifier.subscribe(name, topics).await.unwrap();
    }
    let ended = EventKind::AttentionChanged {
        key: "certificate-diary".into(),
        what: paapeos_core::api::AttentionKind::Certificate,
        severity: Health::Down,
        title: "web/diary".into(),
        detail: "diary.example.org · 2026-01-01".into(),
        module: paapeos_core::model::Module::Security,
        source: Some("issuer".into()),
        over: false,
        since: None,
        about: None,
    };
    bus.publish(ended).await.unwrap();
    notifier.catch_up().await.unwrap();
    assert_eq!(unread_ids(&notifier, "ana").await, [1]);
    assert!(unread_ids(&notifier, "bo").await.is_empty());
    let bo = who("bo", Role::Viewer);
    let page = notifier.read(&Subject::person(&bo), 0, 10).await.unwrap();
    assert!(page.events.is_empty());
}

/// ADR 86: who was let in is told, and can be undone, for a day. Devices that
/// ask meanwhile, each of which is told too, do not push it out.
#[tokio::test]
async fn whoever_was_let_in_today_stays_among_the_notices() {
    let store = Arc::new(MemoryStore::default());
    let bus = bus(&store, 100, 1).await;
    let notifier = house(&store, &bus, "").await;
    let notice = |event: serde_json::Value| serde_json::from_value::<EventKind>(event).unwrap();
    let let_in = notice(serde_json::json!({
        "kind": "device_admitted", "approval": "a1", "subject": "Access approved",
        "text": "Access approved for Ana", "by": "ops", "device": "Firefox", "from": "ops",
    }));
    notifier.tell_operators(let_in, 1).await.unwrap();
    for at in 0..NOTIFICATIONS_KEPT as u64 {
        let asks = notice(serde_json::json!({
            "kind": "device_asking", "text": "Firefox requests access", "device": "Firefox",
            "from": "192.0.2.7",
        }));
        notifier.tell_operators(asks, 2 + at).await.unwrap();
    }
    let (kept, _) = notifier
        .list("ops", false, NOTIFICATIONS_KEPT)
        .await
        .unwrap();
    let there = |one: &Notification| matches!(one.event.kind, EventKind::DeviceAdmitted { .. });
    assert!(kept.iter().any(there), "{} others", kept.len());
}

/// What leaves the server for a user goes to them, and never to somebody whose
/// name is the first half of theirs.
#[test]
fn the_name_of_a_centre_loses_its_generation_and_nothing_else() {
    for (key, name) in [
        ("ana", "ana"),
        ("ana#7", "ana"),
        ("ana#ext", "ana#ext"),
        ("ana#ext#7", "ana#ext"),
    ] {
        assert_eq!(owner_name(key), name, "{key}");
    }
}
