//! The comms use case: routing, the operator's actions, the worker, and
//! every crash point between enqueue and the recorded outcome, on a real
//! file store that is closed and opened again.

use super::*;
use crate::events::Bus;
use paapeos_core::apps::{
    AppId, AppRecord, AppState, Grants, InstalledApp, LocalId, Manifest, Severity,
};
use paapeos_core::async_trait;
use paapeos_core::comms::{
    ChannelEntry, Envelope, QuietHours, RateLimit, RetrySettings, Route, UserAddresses,
};
use paapeos_core::events::{EventKind, Topic};
use paapeos_core::model::{Health, Role};
use paapeos_core::ports::{
    AppStore, EventSink, ManualClock, NotificationStore, PreparedDelivery, StateStore,
};
use paapeos_store::{MemoryStore, RedbStore};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// The far side of a test channel: what was handed over, what to answer,
/// and where to stop as if the server died there.
#[derive(Default)]
struct Wire {
    handed: Mutex<Vec<DeliveryId>>,
    answers: Mutex<VecDeque<Outcome>>,
    refuse_prepare: Mutex<Option<Outcome>>,
    prepared: std::sync::atomic::AtomicUsize,
    hang_in_prepare: AtomicBool,
    hang_before_handing: AtomicBool,
    hang_after_handing: AtomicBool,
    reached: AtomicBool,
}

impl Wire {
    fn handed(&self) -> Vec<DeliveryId> {
        self.handed.lock().unwrap().clone()
    }

    async fn hang(&self) {
        self.reached.store(true, Ordering::SeqCst);
        std::future::pending::<()>().await;
    }
}

/// A channel for tests: it never leaves the process.
struct TestChannel {
    wire: Arc<Wire>,
    kind: AddressKind,
}

struct Ready {
    wire: Arc<Wire>,
    id: DeliveryId,
}

#[async_trait]
impl PreparedDelivery for Ready {
    async fn commit(self: Box<Self>) -> Outcome {
        if self.wire.hang_before_handing.load(Ordering::SeqCst) {
            self.wire.hang().await;
        }
        self.wire.handed.lock().unwrap().push(self.id);
        if self.wire.hang_after_handing.load(Ordering::SeqCst) {
            self.wire.hang().await;
        }
        self.wire
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Outcome::delivered("250 ok"))
    }
}

#[async_trait]
impl Channel for TestChannel {
    fn adapter(&self) -> &'static str {
        "test"
    }

    fn address_kind(&self) -> AddressKind {
        self.kind
    }

    fn default_address(&self) -> Option<String> {
        Some("lab".into())
    }

    fn target(&self) -> String {
        "a test channel".into()
    }

    async fn prepare(&self, envelope: &Envelope) -> Result<Box<dyn PreparedDelivery>, Outcome> {
        self.wire.prepared.fetch_add(1, Ordering::SeqCst);
        if self.wire.hang_in_prepare.load(Ordering::SeqCst) {
            self.wire.hang().await;
        }
        if let Some(outcome) = self.wire.refuse_prepare.lock().unwrap().clone() {
            return Err(outcome);
        }
        Ok(Box::new(Ready {
            wire: self.wire.clone(),
            id: envelope.delivery,
        }))
    }
}

const NOW: u64 = 1_800_000_000;

fn settings() -> CommsSettings {
    let channel = |adapter: &str| ChannelEntry {
        adapter: adapter.into(),
        options: toml::Table::new(),
    };
    CommsSettings {
        enabled: true,
        channels: [
            ("mail".to_string(), channel("test")),
            ("centre".to_string(), channel("centre")),
        ]
        .into(),
        routes: vec![Route {
            kinds: vec![],
            min_priority: Priority::Low,
            channels: vec!["mail".into()],
            digest: false,
        }],
        users: [(
            "ana".to_string(),
            UserAddresses {
                email: Some("ana@example.com".into()),
                push_topic: None,
            },
        )]
        .into(),
        rate_limit: RateLimit {
            per_recipient: 0,
            window_seconds: 60,
        },
        retry: RetrySettings {
            attempts: 3,
            base_seconds: 10,
            max_seconds: 100,
        },
        ..CommsSettings::default()
    }
}

struct Lab {
    comms: Arc<Comms>,
    wire: Arc<Wire>,
    clock: Arc<ManualClock>,
    audit: Arc<MemoryStore>,
}

fn lab_with(
    store: Arc<dyn OutboxStore>,
    settings: CommsSettings,
    clock: Arc<ManualClock>,
    wire: Arc<Wire>,
) -> Lab {
    let audit = Arc::new(MemoryStore::default());
    let mut channels: BTreeMap<String, Arc<dyn Channel>> = BTreeMap::new();
    channels.insert(
        "mail".into(),
        Arc::new(TestChannel {
            wire: wire.clone(),
            kind: AddressKind::Email,
        }),
    );
    channels.insert(
        "centre".into(),
        Arc::new(CentreChannel::new(store.clone(), 50)),
    );
    let comms = Comms::new(store, audit.clone(), clock.clone(), settings, channels).unwrap();
    Lab {
        comms: Arc::new(comms),
        wire,
        clock,
        audit,
    }
}

fn lab(settings: CommsSettings) -> Lab {
    lab_with(
        Arc::new(MemoryStore::default()),
        settings,
        Arc::new(ManualClock::new(NOW)),
        Arc::default(),
    )
}

fn message(kind: MessageKind, priority: Priority) -> Message {
    Message {
        kind,
        priority,
        recipient: Recipient::User("ana".into()),
        subject: "Disk full".into(),
        text: "node-1".into(),
        html: None,
        dedup_key: None,
        place: None,
    }
}

fn operator() -> Principal {
    Principal {
        name: "owner".into(),
        role: Role::Operator,
    }
}

fn viewer() -> Principal {
    Principal {
        name: "tv".into(),
        role: Role::Viewer,
    }
}

async fn delivery(comms: &Comms, id: DeliveryId) -> Delivery {
    comms.store.delivery(id).await.unwrap().unwrap()
}

#[tokio::test]
async fn publish_routes_checks_and_deduplicates() {
    let lab = lab(settings());
    let published = lab
        .comms
        .publish(
            "backups",
            Message {
                dedup_key: Some("disk/node-1".into()),
                ..message(MessageKind::Alert, Priority::High)
            },
        )
        .await
        .unwrap();
    assert_eq!(published.deliveries.len(), 1);
    let first = delivery(&lab.comms, published.deliveries[0]).await;
    assert_eq!(
        (first.channel.as_str(), first.address.as_str()),
        ("mail", "ana@example.com")
    );
    assert_eq!(first.state, DeliveryState::Pending);
    let again = lab
        .comms
        .publish(
            "backups",
            Message {
                dedup_key: Some("disk/node-1".into()),
                ..message(MessageKind::Alert, Priority::High)
            },
        )
        .await
        .unwrap();
    assert!(again.duplicate && again.deliveries.is_empty());

    let invalid = lab
        .comms
        .publish(
            "x",
            Message {
                subject: "a\r\nBcc: x@example.com".into(),
                ..message(MessageKind::Alert, Priority::High)
            },
        )
        .await
        .unwrap_err();
    assert_eq!(invalid.kind(), Some(CommsRefusalKind::Invalid));
    let nobody = lab
        .comms
        .publish(
            "x",
            Message {
                recipient: Recipient::User("bob".into()),
                ..message(MessageKind::Alert, Priority::High)
            },
        )
        .await
        .unwrap_err();
    assert_eq!(nobody.kind(), Some(CommsRefusalKind::Unroutable));
    assert!(nobody.to_string().contains("e-mail address"), "{nobody}");
}

#[tokio::test]
async fn only_operators_send_and_everything_is_audited() {
    let lab = lab(settings());
    let refused = lab
        .comms
        .send(&viewer(), message(MessageKind::Notice, Priority::Normal))
        .await
        .unwrap_err();
    assert_eq!(refused.kind(), Some(CommsRefusalKind::Forbidden));
    let sent = lab
        .comms
        .send(&operator(), message(MessageKind::Notice, Priority::Normal))
        .await
        .unwrap();
    assert_eq!(sent.deliveries.len(), 1);
    let tested = lab.comms.test(&operator(), "centre", None).await.unwrap();
    assert_eq!(
        delivery(&lab.comms, tested.deliveries[0]).await.address,
        "owner"
    );
    let missing = lab.comms.test(&operator(), "fax", None).await.unwrap_err();
    assert_eq!(missing.kind(), Some(CommsRefusalKind::NotFound));
    let events = lab.audit.recent(20).await.unwrap();
    let outcomes: Vec<(String, String, &str)> = events
        .iter()
        .rev()
        .map(|e| (e.actor.clone(), e.action.clone(), e.outcome.slug()))
        .collect();
    assert_eq!(
        outcomes,
        vec![
            ("tv".into(), actions::SEND.into(), "refused"),
            ("owner".into(), actions::SEND.into(), "requested"),
            ("owner".into(), actions::SEND.into(), "succeeded"),
            ("owner".into(), actions::TEST.into(), "requested"),
            ("owner".into(), actions::TEST.into(), "succeeded"),
            ("owner".into(), actions::TEST.into(), "requested"),
            ("owner".into(), actions::TEST.into(), "refused"),
        ]
    );
    assert!(
        !events.iter().any(|e| e.target.contains("Disk full")),
        "no subject in the audit log"
    );
    // Viewers read the outbox without subjects; operators with them.
    let seen = lab
        .comms
        .outbox(Some(&viewer()), None, None, 10)
        .await
        .unwrap();
    assert!(seen
        .entries
        .iter()
        .all(|e| e.summary.as_ref().unwrap().subject.is_none()));
    let seen = lab
        .comms
        .outbox(Some(&operator()), None, None, 1)
        .await
        .unwrap();
    assert!(seen.entries[0].summary.as_ref().unwrap().subject.is_some());
    assert!(seen.next.is_some());
    let bad = lab
        .comms
        .outbox(None, Some("lost"), None, 10)
        .await
        .unwrap_err();
    assert_eq!(bad.kind(), Some(CommsRefusalKind::Invalid));
}

#[tokio::test]
async fn the_worker_retries_with_backoff_then_gives_up() {
    let lab = lab(settings());
    let id = lab
        .comms
        .publish("x", message(MessageKind::Alert, Priority::High))
        .await
        .unwrap()
        .deliveries[0];
    for _ in 0..3 {
        lab.wire
            .answers
            .lock()
            .unwrap()
            .push_back(Outcome::deferred(Reason::Throttled, "421 busy"));
    }
    let first = lab.comms.tick().await.unwrap();
    assert_eq!(first.deferred, 1);
    let after_one = delivery(&lab.comms, id).await;
    assert_eq!(
        (after_one.state, after_one.attempts),
        (DeliveryState::Pending, 1)
    );
    let wait = after_one.due_at - NOW;
    assert!((5..=10).contains(&wait), "{wait}");
    assert_eq!(
        lab.comms.tick().await.unwrap(),
        TickReport::default(),
        "not due yet"
    );
    lab.clock.set(after_one.due_at);
    lab.comms.tick().await.unwrap();
    let after_two = delivery(&lab.comms, id).await;
    assert!((10..=20).contains(&(after_two.due_at - after_one.due_at)));
    lab.clock.set(after_two.due_at);
    let last = lab.comms.tick().await.unwrap();
    assert_eq!(last.dead, 1);
    let dead = delivery(&lab.comms, id).await;
    assert_eq!((dead.state, dead.attempts), (DeliveryState::Dead, 3));
    assert_eq!(lab.wire.handed().len(), 3);
    let audit = lab.audit.recent(1).await.unwrap();
    assert_eq!(audit[0].action, actions::DELIVERY);
    let status = lab.comms.channels().await.unwrap();
    let mail = status.channels.iter().find(|c| c.name == "mail").unwrap();
    assert_eq!(
        mail.stats.deferred, 3,
        "every attempt counts, the last included"
    );

    // An operator sends it again; a viewer may not.
    assert_eq!(
        lab.comms.retry(&viewer(), id).await.unwrap_err().kind(),
        Some(CommsRefusalKind::Forbidden)
    );
    let again = lab.comms.retry(&operator(), id).await.unwrap();
    assert_eq!((again.state, again.attempts), (DeliveryState::Pending, 0));
    assert_eq!(lab.comms.tick().await.unwrap().delivered, 1);
    assert_eq!(
        lab.comms.retry(&operator(), id).await.unwrap_err().kind(),
        Some(CommsRefusalKind::State)
    );
    assert_eq!(
        lab.comms
            .retry(&operator(), DeliveryId(999))
            .await
            .unwrap_err()
            .kind(),
        Some(CommsRefusalKind::NotFound)
    );
}

#[tokio::test]
async fn a_permanent_failure_is_dead_at_once_and_retry_after_is_honoured() {
    let lab = lab(settings());
    let id = lab
        .comms
        .publish("x", message(MessageKind::Alert, Priority::High))
        .await
        .unwrap()
        .deliveries[0];
    *lab.wire.refuse_prepare.lock().unwrap() = Some(Outcome::failed(
        Reason::RecipientRejected,
        "550 no such user",
    ));
    assert_eq!(lab.comms.tick().await.unwrap().dead, 1);
    assert!(
        lab.wire.handed().is_empty(),
        "a refused prepare hands nothing over"
    );
    assert_eq!(delivery(&lab.comms, id).await.attempts, 1);

    *lab.wire.refuse_prepare.lock().unwrap() = None;
    let id = lab
        .comms
        .publish("x", message(MessageKind::Notice, Priority::High))
        .await
        .unwrap()
        .deliveries[0];
    lab.wire
        .answers
        .lock()
        .unwrap()
        .push_back(Outcome::Deferred {
            reason: Reason::Throttled,
            detail: "429".into(),
            retry_after: Some(90),
        });
    lab.comms.tick().await.unwrap();
    assert_eq!(delivery(&lab.comms, id).await.due_at, NOW + 90);
}

#[tokio::test]
async fn quiet_hours_hold_what_can_wait() {
    let mut quiet = settings();
    // NOW is 08:00 UTC.
    quiet.quiet_hours = Some(QuietHours {
        start: "22:00".into(),
        end: "09:00".into(),
        utc_offset_minutes: 0,
        bypass_priority: Priority::Urgent,
    });
    let lab = lab(quiet);
    let held = lab
        .comms
        .publish("x", message(MessageKind::Notice, Priority::High))
        .await
        .unwrap()
        .deliveries[0];
    let urgent = lab
        .comms
        .publish("x", message(MessageKind::Alert, Priority::Urgent))
        .await
        .unwrap()
        .deliveries[0];
    let link = lab
        .comms
        .publish("x", message(MessageKind::Transactional, Priority::Low))
        .await
        .unwrap()
        .deliveries[0];
    let report = lab.comms.tick().await.unwrap();
    assert_eq!(report.delivered, 2);
    assert_eq!(lab.wire.handed(), vec![urgent, link]);
    let waiting = delivery(&lab.comms, held).await;
    assert_eq!(waiting.due_at, NOW - NOW % 86_400 + 9 * 3600);
    assert_eq!(waiting.last.as_ref().unwrap().reason(), Some(Reason::Held));
    lab.clock.set(waiting.due_at);
    assert_eq!(lab.comms.tick().await.unwrap().delivered, 1);
}

#[tokio::test]
async fn the_rate_limit_holds_the_rest() {
    let mut limited = settings();
    limited.rate_limit = RateLimit {
        per_recipient: 2,
        window_seconds: 60,
    };
    let lab = lab(limited);
    for _ in 0..3 {
        lab.comms
            .publish("x", message(MessageKind::Alert, Priority::High))
            .await
            .unwrap();
    }
    let report = lab.comms.tick().await.unwrap();
    assert_eq!((report.delivered, report.held), (2, 1));
    lab.clock.advance(61);
    assert_eq!(lab.comms.tick().await.unwrap().delivered, 1);
    assert_eq!(lab.wire.handed().len(), 3);
}

#[tokio::test]
async fn digests_collect_then_send_once() {
    let mut digest = settings();
    digest.routes[0].digest = true;
    // NOW is on the hour: the next digest is at a minute past.
    digest.digest.every_seconds = 3600;
    digest.digest.offset_seconds = 60;
    let lab = lab(digest);
    let mut ids = Vec::new();
    for subject in ["Backup done", "Update ready", "Certificate renewed"] {
        ids.push(
            lab.comms
                .publish(
                    "x",
                    Message {
                        subject: subject.into(),
                        ..message(MessageKind::Notice, Priority::Low)
                    },
                )
                .await
                .unwrap()
                .deliveries[0],
        );
    }
    assert_eq!(lab.comms.tick().await.unwrap(), TickReport::default());
    let batched = delivery(&lab.comms, ids[0]).await;
    assert_eq!(batched.state, DeliveryState::Batched);
    lab.clock.set(batched.due_at);
    let report = lab.comms.tick().await.unwrap();
    assert_eq!((report.digests, report.delivered), (1, 1));
    let handed = lab.wire.handed();
    assert_eq!(handed.len(), 1);
    for id in &ids {
        let merged = delivery(&lab.comms, *id).await;
        assert_eq!(merged.state, DeliveryState::Merged);
        assert_eq!(merged.merged_into, Some(handed[0]));
    }
    let digest = lab.comms.store.delivery(handed[0]).await.unwrap().unwrap();
    let stored = lab
        .comms
        .store
        .message(digest.message)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.message.subject, "Digest: 3 messages");
    assert!(stored.message.text.contains("Certificate renewed"));
}

// ------------------------------------------------------------ crash points

/// A redb file in a fresh directory, removed when dropped.
struct File(
    std::path::PathBuf,
    #[expect(dead_code, reason = "removed when dropped")] tempfile::TempDir,
);

impl File {
    fn new(name: &str) -> File {
        let guard = tempfile::TempDir::with_prefix(format!("paapeos-comms-{name}-")).unwrap();
        let dir = guard.path().join("d");
        std::fs::create_dir_all(&dir).unwrap();
        File(dir.join("state.redb"), guard)
    }

    fn open(&self) -> Arc<RedbStore> {
        Arc::new(RedbStore::open(&self.0).unwrap())
    }
}

/// Runs a pass until the channel reaches the point it hangs at, then
/// stops it there, as a server that dies at that instant.
async fn crash_during_tick(lab: Lab) {
    let comms = lab.comms.clone();
    let pass = tokio::spawn(async move { comms.tick().await });
    while !lab.wire.reached.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    pass.abort();
    let _ = pass.await;
}

/// Opens the file again, as a new server would, with a fresh far side.
fn restart(file: &File, wire: Arc<Wire>) -> Lab {
    lab_with(
        file.open(),
        settings(),
        Arc::new(ManualClock::new(NOW + 60)),
        wire,
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crash_after_enqueue_delivers_once() {
    let file = File::new("enqueued");
    let id = {
        let lab = lab_with(
            file.open(),
            settings(),
            Arc::new(ManualClock::new(NOW)),
            Arc::default(),
        );
        lab.comms
            .publish("x", message(MessageKind::Alert, Priority::High))
            .await
            .unwrap()
            .deliveries[0]
    };
    let wire: Arc<Wire> = Arc::default();
    let lab = restart(&file, wire.clone());
    assert_eq!(lab.comms.recover().await.unwrap(), 0);
    assert_eq!(lab.comms.tick().await.unwrap().delivered, 1);
    assert_eq!(lab.comms.tick().await.unwrap(), TickReport::default());
    assert_eq!(wire.handed(), vec![id]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crash_while_preparing_sends_it_once_after_the_restart() {
    let file = File::new("preparing");
    let first: Arc<Wire> = Arc::default();
    first.hang_in_prepare.store(true, Ordering::SeqCst);
    let id = {
        let lab = lab_with(
            file.open(),
            settings(),
            Arc::new(ManualClock::new(NOW)),
            first.clone(),
        );
        let id = lab
            .comms
            .publish("x", message(MessageKind::Alert, Priority::High))
            .await
            .unwrap()
            .deliveries[0];
        crash_during_tick(lab).await;
        id
    };
    assert!(first.handed().is_empty());
    let wire: Arc<Wire> = Arc::default();
    let lab = restart(&file, wire.clone());
    assert_eq!(
        lab.comms.recover().await.unwrap(),
        0,
        "nothing was marked sending"
    );
    assert_eq!(lab.comms.tick().await.unwrap().delivered, 1);
    assert_eq!(wire.handed(), vec![id]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crash_after_the_hand_over_is_never_sent_again_on_its_own() {
    let file = File::new("handed");
    let first: Arc<Wire> = Arc::default();
    first.hang_after_handing.store(true, Ordering::SeqCst);
    let id = {
        let lab = lab_with(
            file.open(),
            settings(),
            Arc::new(ManualClock::new(NOW)),
            first.clone(),
        );
        let id = lab
            .comms
            .publish("x", message(MessageKind::Alert, Priority::High))
            .await
            .unwrap()
            .deliveries[0];
        crash_during_tick(lab).await;
        id
    };
    assert_eq!(first.handed(), vec![id], "it reached the other end");
    let wire: Arc<Wire> = Arc::default();
    let lab = restart(&file, wire.clone());
    assert_eq!(lab.comms.recover().await.unwrap(), 1);
    let found = delivery(&lab.comms, id).await;
    assert_eq!(found.state, DeliveryState::Uncertain);
    assert_eq!(
        found.last.as_ref().unwrap().reason(),
        Some(Reason::Interrupted)
    );
    for _ in 0..3 {
        lab.clock.advance(3600);
        lab.comms.tick().await.unwrap();
    }
    assert!(wire.handed().is_empty(), "no duplicate after the restart");
    let audit = lab.audit.recent(1).await.unwrap();
    assert_eq!(audit[0].action, actions::DELIVERY);
    // The operator decides; the copy carries the same delivery id.
    lab.comms.retry(&operator(), id).await.unwrap();
    lab.comms.tick().await.unwrap();
    assert_eq!(wire.handed(), vec![id]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crash_between_the_mark_and_the_hand_over_is_uncertain_too() {
    let file = File::new("marked");
    let first: Arc<Wire> = Arc::default();
    first.hang_before_handing.store(true, Ordering::SeqCst);
    let id = {
        let lab = lab_with(
            file.open(),
            settings(),
            Arc::new(ManualClock::new(NOW)),
            first.clone(),
        );
        let id = lab
            .comms
            .publish("x", message(MessageKind::Alert, Priority::High))
            .await
            .unwrap()
            .deliveries[0];
        crash_during_tick(lab).await;
        id
    };
    assert!(first.handed().is_empty());
    let wire: Arc<Wire> = Arc::default();
    let lab = restart(&file, wire.clone());
    // From the outbox, this point and the one after the hand-over look
    // the same: it must not be sent again on its own.
    assert_eq!(lab.comms.recover().await.unwrap(), 1);
    assert_eq!(
        delivery(&lab.comms, id).await.state,
        DeliveryState::Uncertain
    );
    lab.comms.tick().await.unwrap();
    assert!(wire.handed().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crash_after_the_outcome_changes_nothing() {
    let file = File::new("recorded");
    let first: Arc<Wire> = Arc::default();
    let id = {
        let lab = lab_with(
            file.open(),
            settings(),
            Arc::new(ManualClock::new(NOW)),
            first.clone(),
        );
        let id = lab
            .comms
            .publish("x", message(MessageKind::Alert, Priority::High))
            .await
            .unwrap()
            .deliveries[0];
        assert_eq!(lab.comms.tick().await.unwrap().delivered, 1);
        id
    };
    let wire: Arc<Wire> = Arc::default();
    let lab = restart(&file, wire.clone());
    assert_eq!(lab.comms.recover().await.unwrap(), 0);
    lab.comms.tick().await.unwrap();
    assert!(wire.handed().is_empty());
    assert_eq!(first.handed(), vec![id]);
    assert_eq!(
        delivery(&lab.comms, id).await.state,
        DeliveryState::Delivered
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_centre_lists_once_even_across_a_crash() {
    let file = File::new("centre");
    let mut to_centre = settings();
    to_centre.routes[0].channels = vec!["centre".into()];
    let id = {
        let store = file.open();
        let clock = Arc::new(ManualClock::new(NOW));
        let lab = lab_with(store.clone(), to_centre.clone(), clock, Arc::default());
        let id = lab
            .comms
            .publish("x", message(MessageKind::Alert, Priority::High))
            .await
            .unwrap()
            .deliveries[0];
        // As if the server died between the mark and the listing.
        let found = delivery(&lab.comms, id).await;
        let sending = Delivery {
            state: DeliveryState::Sending,
            attempts: 1,
            ..found.clone()
        };
        assert!(store.update(sending, found.version).await.unwrap());
        id
    };
    let store = file.open();
    let lab = lab_with(
        store.clone(),
        to_centre,
        Arc::new(ManualClock::new(NOW + 60)),
        Arc::default(),
    );
    assert_eq!(lab.comms.recover().await.unwrap(), 1);
    assert_eq!(
        delivery(&lab.comms, id).await.state,
        DeliveryState::Pending,
        "exactly once: sent again"
    );
    assert_eq!(lab.comms.tick().await.unwrap().delivered, 1);
    lab.comms.tick().await.unwrap();
    let listed = store.notifications("ana", false, 10).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert!(
        matches!(&listed[0].event.kind, EventKind::Message { delivery, .. } if *delivery == id.0)
    );
    assert_eq!(
        delivery(&lab.comms, id).await.state,
        DeliveryState::Delivered
    );
}

#[tokio::test]
async fn centre_delivery_uses_the_current_roster_generation() {
    let store = Arc::new(MemoryStore::default());
    let roster = paapeos_core::roster::Roster::from_table(
        &toml::from_str("[people.ana]\nrole = \"member\"\ngeneration = 4\n").unwrap(),
    )
    .unwrap();
    let mut channels: BTreeMap<String, Arc<dyn Channel>> = BTreeMap::new();
    channels.insert(
        "centre".into(),
        Arc::new(
            CentreChannel::new(store.clone(), 50)
                .with_roster(Arc::new(std::sync::RwLock::new(roster))),
        ),
    );
    let mut settings = settings();
    settings.channels.remove("mail");
    settings.routes[0].channels = vec!["centre".into()];
    let comms = Comms::new(
        store.clone(),
        Arc::new(MemoryStore::default()),
        Arc::new(ManualClock::new(NOW)),
        settings,
        channels,
    )
    .unwrap();
    comms
        .publish("x", message(MessageKind::Notice, Priority::Normal))
        .await
        .unwrap();
    comms.tick().await.unwrap();
    assert_eq!(
        store.notifications("ana#4", false, 10).await.unwrap().len(),
        1
    );
    assert!(store
        .notifications("ana", false, 10)
        .await
        .unwrap()
        .is_empty());
}

// ------------------------------------------------------------------ events

const APP: &str = "manifest_version = 1\n[app]\nid = \"finance\"\nversion = \"1.0.0\"\nname = \"Finance\"\nsection = \"apps\"\nicon = \"apps\"\nlevels = [\"shortcut\", \"notifications\"]\n[entry]\nkind = \"http\"\nprotocol = \"paapeos-app/1\"\n[permissions]\nnotify = true\n[[events]]\nid = \"bill_due\"\ntitle = \"Bill due\"\nseverity = \"warning\"\nnotify = \"opt_in\"\n";

fn finance(notify: bool) -> AppRecord {
    AppRecord {
        app: InstalledApp {
            manifest: Manifest::from_toml(APP).unwrap(),
            state: AppState::Enabled,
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

fn bill() -> EventKind {
    EventKind::AppEvent {
        app: AppId::new("finance").unwrap(),
        event: LocalId::new("bill_due").unwrap(),
        key: "electricity".into(),
        text: "Electricity is due.\r\nFake: line".into(),
        severity: Severity::Warning,
        resolved: false,
        url: None,
    }
}

#[tokio::test]
async fn events_become_messages_only_where_allowed() {
    let store = Arc::new(MemoryStore::default());
    let mut rules = settings();
    rules.events = vec![paapeos_core::comms::EventRule {
        topics: vec![Topic::Health, "app:finance".parse().unwrap()],
        kind: MessageKind::Alert,
        priority: Priority::High,
        to: vec!["ana".into()],
    }];
    let lab = lab_with(
        store.clone(),
        rules,
        Arc::new(ManualClock::new(NOW)),
        Arc::default(),
    );
    let bus = Arc::new(
        Bus::new(store.clone(), Arc::new(ManualClock::new(NOW)), 1000, 8)
            .await
            .unwrap(),
    );
    // What happened before the relay first ran is not sent.
    bus.publish(EventKind::TaskFinished {
        task: 1,
        state: "failed".into(),
    })
    .await
    .unwrap();
    let relay = EventRelay::new(
        lab.comms.clone(),
        bus.clone(),
        store.clone(),
        Some(store.clone()),
    );
    assert_eq!(relay.catch_up().await.unwrap(), 0);

    bus.publish(EventKind::HealthChanged {
        subject: "web".into(),
        from: Health::Up,
        to: Health::Down,
    })
    .await
    .unwrap();
    bus.publish(EventKind::TaskFinished {
        task: 2,
        state: "failed".into(),
    })
    .await
    .unwrap();
    // The app is not granted notify: its event gives nothing.
    store.put_app(finance(false), None).await.unwrap();
    bus.publish(bill()).await.unwrap();
    assert_eq!(
        relay.catch_up().await.unwrap(),
        1,
        "health only; tasks have no rule"
    );
    let record = store
        .app(&AppId::new("finance").unwrap())
        .await
        .unwrap()
        .unwrap();
    store
        .put_app(finance(true), Some(record.app.revision))
        .await
        .unwrap();
    bus.publish(bill()).await.unwrap();
    assert_eq!(relay.catch_up().await.unwrap(), 1);
    let outbox = lab
        .comms
        .outbox(Some(&operator()), None, None, 10)
        .await
        .unwrap();
    assert_eq!(outbox.entries.len(), 2);
    let newest = outbox.entries[0].summary.as_ref().unwrap();
    assert_eq!(newest.source, "app:finance");
    assert!(!newest
        .subject
        .as_ref()
        .unwrap()
        .chars()
        .any(char::is_control));
    assert_eq!(newest.kind, MessageKind::Alert);

    // Read the last event again (a crash before the cursor was saved):
    // its deduplication key stops a second send.
    let last = bus.last();
    store
        .put(relay::CURSOR_KEY, (last - 1).to_be_bytes().to_vec())
        .await
        .unwrap();
    relay.catch_up().await.unwrap();
    let outbox = lab
        .comms
        .outbox(Some(&operator()), None, None, 10)
        .await
        .unwrap();
    assert_eq!(outbox.entries.len(), 2, "no duplicate");
}

#[tokio::test]
async fn a_channel_that_cannot_be_reached_is_not_tried_again_in_the_same_pass() {
    // Each try of an unreachable mail server costs a full timeout (30
    // seconds by default, up to two minutes for SMTP), and the worker
    // sends one delivery at a time: trying every waiting delivery of that
    // server in one pass would keep the other channels waiting.
    let mut settings = settings();
    settings.routes[0].channels.push("centre".into());
    let lab = lab(settings);
    for _ in 0..5 {
        lab.comms
            .publish("x", message(MessageKind::Alert, Priority::High))
            .await
            .unwrap();
    }
    *lab.wire.refuse_prepare.lock().unwrap() = Some(Outcome::deferred(
        Reason::Unreachable,
        "connection timed out",
    ));
    let report = lab.comms.tick().await.unwrap();
    assert_eq!(lab.wire.prepared.load(Ordering::SeqCst), 1, "{report:?}");
    assert_eq!(report.delivered, 5, "the centre is not held up: {report:?}");
    assert_eq!((report.deferred, report.held), (1, 4), "{report:?}");
    // The held ones were not tried: no attempt counted, due again soon.
    let held = lab
        .comms
        .outbox(None, Some("pending"), None, 10)
        .await
        .unwrap();
    assert_eq!(held.entries.len(), 5);
    assert_eq!(
        held.entries
            .iter()
            .filter(|entry| entry.delivery.attempts == 0)
            .count(),
        4
    );
    assert_eq!(lab.comms.tick().await.unwrap(), TickReport::default());
    lab.clock.set(NOW + 10);
    *lab.wire.refuse_prepare.lock().unwrap() = None;
    let later = lab.comms.tick().await.unwrap();
    assert!(later.delivered >= 4, "{later:?}");
}

#[tokio::test]
async fn the_outbox_forgets_what_settled_long_ago_never_what_waits() {
    let lab = lab(CommsSettings {
        outbox_days: 2,
        ..settings()
    });
    // One delivered, one that will fail for good, one left pending.
    let delivered = lab
        .comms
        .publish("x", message(MessageKind::Alert, Priority::High))
        .await
        .unwrap()
        .deliveries[0];
    lab.comms.tick().await.unwrap();
    assert_eq!(
        delivery(&lab.comms, delivered).await.state,
        DeliveryState::Delivered
    );
    lab.wire
        .answers
        .lock()
        .unwrap()
        .push_back(Outcome::failed(Reason::Rejected, "550 no such user"));
    let dead = lab
        .comms
        .publish("x", message(MessageKind::Alert, Priority::High))
        .await
        .unwrap()
        .deliveries[0];
    lab.comms.tick().await.unwrap();
    assert_eq!(delivery(&lab.comms, dead).await.state, DeliveryState::Dead);
    for _ in 0..3 {
        lab.wire
            .answers
            .lock()
            .unwrap()
            .push_back(Outcome::deferred(Reason::Throttled, "421 busy"));
    }
    let waiting = lab
        .comms
        .publish("x", message(MessageKind::Alert, Priority::High))
        .await
        .unwrap()
        .deliveries[0];
    lab.comms.tick().await.unwrap();
    assert_eq!(
        delivery(&lab.comms, waiting).await.state,
        DeliveryState::Pending
    );

    // Not old enough yet.
    assert_eq!(lab.comms.prune().await.unwrap(), 0);
    // Long after: what settled goes; what waits stays.
    lab.clock.set(NOW + 3 * 86_400);
    assert_eq!(lab.comms.prune().await.unwrap(), 2);
    assert!(lab.comms.store.delivery(delivered).await.unwrap().is_none());
    assert!(lab.comms.store.delivery(dead).await.unwrap().is_none());
    assert!(lab.comms.store.delivery(waiting).await.unwrap().is_some());
    // An outbox that keeps everything keeps everything.
    let keeper = self::lab(CommsSettings {
        outbox_days: 0,
        ..settings()
    });
    keeper
        .comms
        .publish("x", message(MessageKind::Alert, Priority::High))
        .await
        .unwrap();
    keeper.comms.tick().await.unwrap();
    keeper.clock.set(NOW + 10_000 * 86_400);
    assert_eq!(keeper.comms.prune().await.unwrap(), 0);
}

#[tokio::test]
async fn a_message_published_after_the_routes_change_takes_the_new_channel() {
    let lab = lab(settings());
    let publish = |subject: &str| {
        let message = Message {
            subject: subject.into(),
            ..message(MessageKind::Alert, Priority::High)
        };
        lab.comms.publish("test", message)
    };
    let before = publish("before").await.unwrap();
    let mut routes = lab.comms.settings().routes.clone();
    routes[0].channels = vec!["centre".into()];
    lab.comms.set_routes(routes);
    let after = publish("after").await.unwrap();
    let comms = &lab.comms;
    let channel = |id| async move { delivery(comms, id).await.channel };
    // What was queued keeps the channel it was planned for.
    assert_eq!(channel(before.deliveries[0]).await, "mail");
    assert_eq!(after.deliveries.len(), 1);
    assert_eq!(channel(after.deliveries[0]).await, "centre");
}

#[tokio::test]
async fn an_event_about_a_service_with_a_rule_goes_only_to_who_it_names() {
    let store = Arc::new(MemoryStore::default());
    let mut rules = settings();
    rules.events = vec![paapeos_core::comms::EventRule {
        topics: vec![Topic::Health],
        kind: MessageKind::Alert,
        priority: Priority::High,
        to: vec!["ana".into(), "bo".into(), "ops@example.org".into()],
    }];
    let clock = Arc::new(ManualClock::new(NOW));
    let lab = lab_with(store.clone(), rules, clock.clone(), Arc::default());
    let bus = Arc::new(Bus::new(store.clone(), clock, 1000, 8).await.unwrap());
    let people = ["ana", "bo"].map(|name| (name.to_string(), Role::Viewer));
    let roster = paapeos_core::roster::Roster::of_tokens(people);
    let readers = Arc::new(crate::events::Readers::new(
        Some(Arc::new(std::sync::RwLock::new(roster))),
        None,
    ));
    let relay = EventRelay::new(lab.comms.clone(), bus.clone(), store.clone(), None)
        .with_readers(readers.clone());
    relay.catch_up().await.unwrap();
    let sent = |readers: &crate::events::Readers, rules: &str| {
        readers.set_access(toml::from_str(rules).unwrap());
        let (bus, relay) = (&bus, &relay);
        async move {
            bus.publish(EventKind::HealthChanged {
                subject: "diary".into(),
                from: Health::Up,
                to: Health::Down,
            })
            .await
            .unwrap();
            relay.catch_up().await.unwrap()
        }
    };
    let everyone = sent(&readers, "").await;
    assert!(everyone >= 2, "{everyone}");
    let ana = "[services.diary.people]\nana = \"read\"\n";
    assert_eq!(sent(&readers, ana).await, 1);
    assert_eq!(sent(&readers, "[services.diary]\n").await, 0);
    let newest = lab.comms.outbox(Some(&operator()), None, None, 10).await;
    assert_eq!(newest.unwrap().entries.len(), everyone + 1);
}

#[tokio::test]
async fn what_is_down_is_louder_than_what_came_back() {
    let store = Arc::new(MemoryStore::default());
    let mut rules = settings();
    rules.routes = vec![Route {
        channels: vec!["centre".into()],
        ..rules.routes[0].clone()
    }];
    rules.routes[0].kinds.clear();
    rules.routes[0].min_priority = Priority::Low;
    rules.events = vec![paapeos_core::comms::EventRule {
        topics: vec![Topic::Health, Topic::Attention, Topic::Tasks],
        kind: MessageKind::Alert,
        priority: Priority::Urgent,
        to: vec!["ana".into()],
    }];
    let clock = Arc::new(ManualClock::new(NOW));
    let lab = lab_with(store.clone(), rules, clock.clone(), Arc::default());
    lab.comms.set_language(Lang::Pt);
    let bus = Arc::new(Bus::new(store.clone(), clock, 1000, 8).await.unwrap());
    let relay = EventRelay::new(lab.comms.clone(), bus.clone(), store.clone(), None);
    relay.catch_up().await.unwrap();
    let health = |from, to| EventKind::HealthChanged {
        subject: "web".into(),
        from,
        to,
    };
    let disk = |severity, over| EventKind::AttentionChanged {
        key: "storage-nas-sdb".into(),
        what: paapeos_core::api::AttentionKind::Storage,
        severity,
        title: "nas · sdb".into(),
        detail: "{at}\r\nDisk 8TB".into(),
        module: paapeos_core::model::Module::Storage,
        source: Some("metrics".into()),
        over,
        since: None,
        about: None,
    };
    let task = EventKind::TaskFinished {
        task: 7,
        state: "failed".into(),
    };
    use Health::{Degraded, Down, Up};
    use MessageKind::{Alert, Notice};
    for (event, kind, priority, subject) in [
        (health(Up, Down), Alert, Priority::Urgent, "web: Fora do ar"),
        (health(Down, Degraded), Alert, Priority::High, "web: "),
        (health(Down, Up), Notice, Priority::Low, "web: "),
        (disk(Down, false), Alert, Priority::Urgent, "nas · sdb"),
        (disk(Degraded, false), Alert, Priority::High, "nas · sdb"),
        (
            disk(Down, true),
            Notice,
            Priority::Low,
            "Terminou: nas · sdb",
        ),
        (task, Alert, Priority::Urgent, "Tarefa 7"),
    ] {
        bus.publish(event).await.unwrap();
        assert_eq!(relay.catch_up().await.unwrap(), 1);
        let outbox = lab
            .comms
            .outbox(Some(&operator()), None, None, 1)
            .await
            .unwrap();
        let sent = outbox.entries[0].summary.as_ref().unwrap();
        assert_eq!((sent.kind, sent.priority), (kind, priority), "{sent:?}");
        let written = sent.subject.as_deref().unwrap();
        assert!(written.contains(subject), "{written}");
    }
}

/// Whoever is sent only alerts is sent the end of one too.
#[tokio::test]
async fn the_word_that_it_passed_goes_where_the_alert_went() {
    let store = Arc::new(MemoryStore::default());
    let mut rules = settings();
    rules.routes = vec![Route {
        kinds: vec![MessageKind::Alert],
        min_priority: Priority::High,
        channels: vec!["centre".into()],
        ..rules.routes[0].clone()
    }];
    rules.events = vec![paapeos_core::comms::EventRule {
        topics: vec![Topic::Attention, Topic::Health],
        kind: MessageKind::Alert,
        priority: Priority::Urgent,
        to: vec!["ana".into()],
    }];
    let clock = Arc::new(ManualClock::new(NOW));
    let lab = lab_with(store.clone(), rules, clock.clone(), Arc::default());
    let bus = Arc::new(Bus::new(store.clone(), clock, 1000, 8).await.unwrap());
    let relay = EventRelay::new(lab.comms.clone(), bus.clone(), store.clone(), None);
    relay.catch_up().await.unwrap();
    let alert = |over| EventKind::AttentionChanged {
        key: "alert-films".into(),
        what: paapeos_core::api::AttentionKind::Alert,
        severity: Health::Down,
        title: "Films".into(),
        detail: "Films is failing the health check".into(),
        module: paapeos_core::model::Module::Monitoring,
        source: Some("alerts".into()),
        over,
        since: Some(paapeos_core::model::time::rfc3339(NOW - 6 * 3600)),
        about: Some("service:films".into()),
    };
    let health = |from, to| EventKind::HealthChanged {
        subject: "films".into(),
        from,
        to,
    };
    // The service, then the alert about it: one message, and one end.
    for (event, sent) in [
        (health(Health::Up, Health::Down), 1),
        (alert(false), 0),
        (health(Health::Down, Health::Up), 0),
        (alert(true), 1),
    ] {
        bus.publish(event.clone()).await.unwrap();
        assert_eq!(relay.catch_up().await.unwrap(), sent, "{event:?}");
    }
    let i18n = paapeos_core::presentation::i18n::I18n::load().unwrap();
    let at = paapeos_core::model::time::rfc3339(NOW);
    let event = |kind| paapeos_core::events::Event {
        seq: 1,
        at: at.clone(),
        kind,
    };
    // While it lasts a message does not say for how long: it is read later.
    let (_, begun) = relay::describe(&event(alert(false)), &i18n, Lang::En).unwrap();
    assert!(
        begun.contains("It began at ") && !begun.contains("6 h"),
        "{begun}"
    );
    let (_, over) = relay::describe(&event(alert(true)), &i18n, Lang::En).unwrap();
    assert!(over.contains("lasted 6 h"), "{over}");
}

fn asked(state: &str) -> EventKind {
    EventKind::RequestChanged {
        source: "asks".into(),
        request: "42".into(),
        title: "Echo Valley".into(),
        what: "tv".into(),
        state: state.into(),
    }
}

fn moved(from: &[&str], to: &[&str]) -> EventKind {
    let list = |all: &[&str]| all.iter().map(|one| (*one).to_string()).collect();
    EventKind::DeviceMoved {
        device: "gama".into(),
        from: list(from),
        to: list(to),
    }
}

#[test]
fn every_event_is_described_whole_in_every_language() {
    let i18n = paapeos_core::presentation::i18n::I18n::load().unwrap();
    let app = AppId::new("wiki").unwrap();
    let kinds = [
        EventKind::HealthChanged {
            subject: "web".into(),
            from: Health::Up,
            to: Health::Down,
        },
        EventKind::ActionRan {
            action: "workload.restart".into(),
            target: "cluster/web/wiki".into(),
            actor: "ana".into(),
            outcome: AuditOutcome::Succeeded,
        },
        EventKind::AppInstalled {
            app: app.clone(),
            version: "1.0.0".parse().unwrap(),
            actor: "ana".into(),
        },
        EventKind::AppUpdated {
            app: app.clone(),
            from: "1.0.0".parse().unwrap(),
            to: "1.1.0".parse().unwrap(),
            actor: "ana".into(),
        },
        EventKind::AppRemoved {
            app: app.clone(),
            actor: "ana".into(),
        },
        EventKind::AppStateChanged {
            app,
            enabled: false,
            actor: "ana".into(),
        },
        EventKind::TaskFinished {
            task: 7,
            state: "failed".into(),
        },
        EventKind::AttentionChanged {
            key: "dns-main".into(),
            what: paapeos_core::api::AttentionKind::Dns,
            severity: Health::Down,
            title: "Main DNS".into(),
            detail: String::new(),
            module: paapeos_core::model::Module::Network,
            source: None,
            over: true,
            since: None,
            about: None,
        },
        bill(),
        asked("asked"),
        asked("partial"),
        asked("stuck"),
        asked("available"),
        asked("declined"),
        asked("failed"),
        moved(&["alfa", "beta"], &["edge"]),
        moved(&["alfa"], &[]),
        moved(&[], &["edge"]),
    ];
    for lang in Lang::ALL {
        for (seq, kind) in (1..).zip(kinds.clone()) {
            let at = "2026-12-23T10:00:00Z".to_string();
            let event = paapeos_core::events::Event { seq, at, kind };
            let (subject, text) = relay::describe(&event, &i18n, lang).unwrap();
            for written in [&subject, &text] {
                assert!(!written.contains(['{', '}']), "{lang:?}: {written}");
                assert!(!written.contains("event."), "{lang:?}: {written}");
            }
        }
    }
}
