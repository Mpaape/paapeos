//! The updates use case against fake adapters: what a scan finds and
//! decides, applying with its checks, putting back what got worse, the
//! slots, the permissions, and every crash point of a run.

use super::*;
use paapeos_core::async_trait;
use paapeos_core::model::Role;
use paapeos_core::ports::{ManualClock, ProviderError, ProviderResult, StateStore};
use paapeos_core::updates::policy::Why;
use paapeos_core::updates::ports::{Found, PackageQuery};
use paapeos_core::updates::run::{RunState, Trigger};
use paapeos_core::updates::version::ChangeClass;
use paapeos_core::updates::{
    Advisories, Advisory, Coverage, ImageContents, ImageRef, Installed, InstalledItem, ItemHealth,
    Severity, Snapshots, Traits,
};
use paapeos_store::MemoryStore;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

mod indexed;
mod install;
mod programs;

const A: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const C: &str = "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const REGISTRY: &str = "registry.example.org";
/// Thursday 2026-12-17 10:00 UTC: neither a night nor the window.
const NOON: u64 = 1_797_501_600;

fn image(tag: &str, digest: Option<&str>) -> String {
    let mut text = format!("{REGISTRY}/lab/site:{tag}");
    if let Some(digest) = digest {
        text.push('@');
        text.push_str(digest);
    }
    text
}

fn site() -> ItemRef {
    "image:cluster/web/site/app".parse().unwrap()
}

/// A record written into a store: where, under which key, what.
type Landing = (Arc<MemoryStore>, String, Vec<u8>);

/// What runs, as a fake inventory, registry and cluster all see it.
struct Lab {
    current: Mutex<String>,
    traits: Mutex<Traits>,
    /// How each image reference does once applied.
    health: Mutex<BTreeMap<String, ItemHealth>>,
    applied: Mutex<Vec<String>>,
    hang_before_apply: AtomicBool,
    hang_after_apply: AtomicBool,
    reached: AtomicUsize,
    tags: Mutex<Vec<String>>,
    /// Images whose containers restart again and again once they run.
    crashing: Mutex<BTreeSet<String>>,
    health_calls: AtomicUsize,
    /// The digest its instances run, when the declared reference has none.
    running: Mutex<Option<String>>,
    /// How many more times writing this target fails.
    fail_target: Mutex<Option<(String, usize)>>,
    /// How many more times reading what it runs fails.
    fail_current: AtomicUsize,
    /// Written into the store when the registry is asked: a person's
    /// choice landing while a scan runs.
    on_tags: Mutex<Option<Landing>>,
}

fn healthy() -> ItemHealth {
    ItemHealth {
        ready: 2,
        desired: 2,
        rolled_out: true,
        failing: false,
        restarts: 0,
    }
}

impl Lab {
    fn new(current: &str) -> Arc<Lab> {
        Arc::new(Lab {
            current: Mutex::new(current.to_string()),
            traits: Mutex::new(Traits::default()),
            health: Mutex::new(BTreeMap::new()),
            applied: Mutex::new(Vec::new()),
            hang_before_apply: AtomicBool::new(false),
            hang_after_apply: AtomicBool::new(false),
            reached: AtomicUsize::new(0),
            tags: Mutex::new(vec!["1.0.0".into(), "1.0.1".into(), "2.0.0".into()]),
            crashing: Mutex::new(BTreeSet::new()),
            health_calls: AtomicUsize::new(0),
            running: Mutex::new(None),
            fail_target: Mutex::new(None),
            fail_current: AtomicUsize::new(0),
            on_tags: Mutex::new(None),
        })
    }

    fn current(&self) -> String {
        self.current.lock().unwrap().clone()
    }

    async fn hang(&self) {
        self.reached.fetch_add(1, Ordering::SeqCst);
        std::future::pending::<()>().await;
    }
}

#[async_trait]
impl Inventory for Lab {
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>> {
        let image: ImageRef = self.current().parse().unwrap();
        Ok(vec![InstalledItem {
            item: site(),
            installed: Installed::Image {
                running: image
                    .digest
                    .clone()
                    .or_else(|| self.running.lock().unwrap().clone()),
                image,
            },
            traits: *self.traits.lock().unwrap(),
            health: Some(healthy()),
            product: None,
        }])
    }
}

#[async_trait]
impl Registry for Lab {
    async fn tags(&self, _: &ImageRef) -> ProviderResult<Vec<String>> {
        let landing = self.on_tags.lock().unwrap().take();
        if let Some((store, key, value)) = landing {
            store.put(&key, value).await.unwrap();
        }
        Ok(self.tags.lock().unwrap().clone())
    }

    async fn digest(&self, _: &ImageRef, tag: &str) -> ProviderResult<String> {
        Ok(match tag {
            "1.0.0" => A,
            "1.0.1" => B,
            _ => C,
        }
        .to_string())
    }
}

#[async_trait]
impl Updater for Lab {
    fn handles(&self, item: &ItemRef) -> bool {
        item.source == "cluster"
    }

    async fn current(&self, _: &ItemRef) -> ProviderResult<String> {
        let left = self.fail_current.load(Ordering::SeqCst);
        if left > 0 {
            self.fail_current.store(left - 1, Ordering::SeqCst);
            return Err(ProviderError::Unreachable(
                "the API server is not up yet".into(),
            ));
        }
        Ok(self.current())
    }

    async fn apply(&self, _: &ItemRef, target: &str) -> ProviderResult<()> {
        if self.hang_before_apply.load(Ordering::SeqCst) {
            self.hang().await;
        }
        {
            let mut fail = self.fail_target.lock().unwrap();
            if let Some((failing, left)) = fail.as_mut() {
                if failing == target && *left > 0 {
                    *left -= 1;
                    return Err(ProviderError::Unreachable("a moment of trouble".into()));
                }
            }
        }
        *self.current.lock().unwrap() = target.to_string();
        self.applied.lock().unwrap().push(target.to_string());
        if self.hang_after_apply.load(Ordering::SeqCst) {
            self.hang().await;
        }
        Ok(())
    }

    async fn health(&self, _: &ItemRef) -> ProviderResult<ItemHealth> {
        let calls = self.health_calls.fetch_add(1, Ordering::SeqCst) as u64;
        let current = self.current();
        let mut health = self
            .health
            .lock()
            .unwrap()
            .get(&current)
            .copied()
            .unwrap_or_else(healthy);
        if self.crashing.lock().unwrap().contains(&current) {
            health.restarts = calls;
        }
        Ok(health)
    }
}

struct Sick(&'static str);

#[async_trait]
impl LabHealth for Sick {
    async fn trouble(&self, _: &ItemRef) -> Option<String> {
        Some(self.0.to_string())
    }
}

/// Snapshots that answer a name, or fail with a reason.
struct Takes(Result<&'static str, &'static str>);

#[async_trait]
impl Snapshots for Takes {
    fn can(&self, _: &ItemRef) -> bool {
        true
    }

    async fn snapshot(&self, _: &ItemRef, _: &str) -> ProviderResult<String> {
        self.0
            .map(str::to_string)
            .map_err(|why| ProviderError::Unsupported(why.into()))
    }
}

/// Somebody else changes what runs while the snapshot is taken.
struct Meanwhile(Arc<Lab>, String, Takes);

#[async_trait]
impl Snapshots for Meanwhile {
    fn can(&self, _: &ItemRef) -> bool {
        true
    }

    async fn snapshot(&self, item: &ItemRef, label: &str) -> ProviderResult<String> {
        *self.0.current.lock().unwrap() = self.1.clone();
        self.2.snapshot(item, label).await
    }
}

struct Failing;

#[async_trait]
impl Inventory for Failing {
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>> {
        Err(ProviderError::Unreachable("down".into()))
    }
}

fn settings(apply: bool) -> UpdatesSettings {
    let mut settings = UpdatesSettings {
        enabled: true,
        apply,
        ..UpdatesSettings::default()
    };
    settings.sources.registries = true;
    settings
}

struct World {
    lab: Arc<Lab>,
    store: Arc<MemoryStore>,
    clock: Arc<ManualClock>,
    snapshots: Vec<Arc<dyn Snapshots>>,
}

impl World {
    fn new(current: &str) -> World {
        World {
            lab: Lab::new(current),
            store: Arc::new(MemoryStore::default()),
            clock: Arc::new(ManualClock::new(NOON)),
            snapshots: Vec::new(),
        }
    }

    /// A use case over the same lab and store: what a restarted server
    /// would build.
    fn updates(&self, settings: UpdatesSettings, lab: Option<Arc<dyn LabHealth>>) -> Arc<Updates> {
        self.updates_told_to(settings, lab, self.store.clone())
    }

    /// The same with an audit log of the test's own.
    fn updates_told_to(
        &self,
        settings: UpdatesSettings,
        lab: Option<Arc<dyn LabHealth>>,
        audit: Arc<dyn AuditLog>,
    ) -> Arc<Updates> {
        let adapters = Adapters {
            inventories: vec![("cluster".into(), self.lab.clone() as Arc<dyn Inventory>)],
            registry: Some(self.lab.clone()),
            updaters: vec![self.lab.clone()],
            lab,
            snapshots: self.snapshots.clone(),
            ..Adapters::default()
        };
        Arc::new(
            Updates::new(
                settings,
                adapters,
                self.store.clone(),
                audit,
                self.clock.clone(),
            )
            .with_poll(Duration::from_millis(5))
            .with_settle(Duration::from_millis(30)),
        )
    }

    async fn runs(&self, updates: &Updates) -> Vec<Run> {
        updates.runs(None, 100).await.unwrap()
    }

    async fn audit(&self) -> Vec<AuditEvent> {
        self.store.recent(1000).await.unwrap()
    }
}

fn operator() -> Principal {
    Principal {
        name: "ana".into(),
        role: Role::Operator,
    }
}

async fn until_ended(updates: &Updates) -> Run {
    for _ in 0..2000 {
        if let Some(run) = updates.runs(None, 1).await.unwrap().into_iter().next() {
            if run.state.ended() {
                return run;
            }
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the run did not end");
}

async fn until_reached(lab: &Lab, count: usize) {
    for _ in 0..2000 {
        if lab.reached.load(Ordering::SeqCst) >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the hang point was not reached");
}

#[tokio::test]
async fn a_scan_finds_the_patch_and_waits_for_the_window() {
    let world = World::new(&image("1.0.0", Some(A)));
    let updates = world.updates(settings(true), None);
    let scan = updates.scan().await.unwrap();
    let status = &scan.items[0];
    let candidate = status.candidate.as_ref().unwrap();
    assert_eq!(candidate.class, ChangeClass::Patch);
    assert_eq!(candidate.target, image("1.0.1", Some(B)));
    assert_eq!(candidate.beyond.as_deref(), Some("2.0.0"));
    assert_eq!(status.decision.when, When::Window);
    assert_eq!(
        status.coverage,
        paapeos_core::updates::Coverage::NotChecked,
        "no advisory source is on: not checked, never 'none'"
    );
    // 2027-01-03, the first Sunday, at 03:00.
    assert_eq!(status.next, Some(1_798_945_200));
    // Kept: a new use case over the same store reads it.
    let again = world.updates(settings(true), None);
    assert_eq!(again.last_scan().await.unwrap().unwrap(), scan);
}

#[tokio::test]
async fn a_floating_tag_is_pinned_by_a_person_only() {
    let world = World::new(&format!("{REGISTRY}/lab/site:latest"));
    let updates = world.updates(settings(true), None);
    let scan = updates.scan().await.unwrap();
    let status = &scan.items[0];
    let candidate = status.candidate.as_ref().unwrap();
    assert_eq!(candidate.class, ChangeClass::Pin);
    assert_eq!(candidate.target, format!("{REGISTRY}/lab/site:latest@{C}"));
    assert_eq!(
        (status.decision.when, status.decision.why),
        (When::Manual, Why::Floating)
    );
}

#[tokio::test]
async fn a_floating_tag_running_the_same_digest_is_not_an_update() {
    let world = World::new(&format!("{REGISTRY}/lab/site:latest"));
    *world.lab.running.lock().unwrap() = Some(C.to_string());
    let updates = world.updates(settings(true), None);
    let scan = updates.scan().await.unwrap();
    assert!(scan.items[0].candidate.is_none());
    assert_eq!(scan.items[0].decision.when, When::UpToDate);
}

#[tokio::test]
async fn the_same_digest_cut_short_is_not_an_update() {
    let world = World::new(&image("1.0.0", None));
    *world.lab.tags.lock().unwrap() = vec!["1.0.0".into()];
    *world.lab.running.lock().unwrap() = Some("sha256:aaaaaaaa".to_string());
    let updates = world.updates(settings(true), None);
    let scan = updates.scan().await.unwrap();
    assert!(scan.items[0].candidate.is_none());
    assert_eq!(scan.items[0].decision.when, When::UpToDate);
}

#[tokio::test]
async fn registries_off_says_so() {
    let world = World::new(&image("1.0.0", Some(A)));
    let mut off = settings(false);
    off.sources.registries = false;
    let scan = world.updates(off, None).scan().await.unwrap();
    assert!(scan.items[0].candidate.is_none());
    assert!(scan.items[0]
        .newer_error
        .as_deref()
        .unwrap()
        .contains("registries"));
}

#[tokio::test]
async fn a_failing_source_is_named_and_the_rest_goes_on() {
    let world = World::new(&image("1.0.0", Some(A)));
    let adapters = Adapters {
        inventories: vec![
            ("cluster".into(), world.lab.clone() as Arc<dyn Inventory>),
            ("engine".into(), Arc::new(Failing)),
        ],
        registry: Some(world.lab.clone()),
        ..Adapters::default()
    };
    let updates = Updates::new(
        settings(false),
        adapters,
        world.store.clone(),
        world.store.clone(),
        world.clock.clone(),
    );
    let scan = updates.scan().await.unwrap();
    assert_eq!(scan.items.len(), 1);
    let engine = scan
        .sources
        .iter()
        .find(|s| s.name == "inventory:engine")
        .unwrap();
    assert!(!engine.ok);
}

/// An audit log that notes each end of a run it is told when the run already
/// reads as ended: a server that stops in between would never tell it.
struct Told {
    store: Arc<MemoryStore>,
    late: Mutex<Vec<String>>,
}

#[async_trait]
impl AuditLog for Told {
    async fn record(&self, event: AuditEvent) -> ProviderResult<()> {
        for key in self.store.keys("updates.run/").await? {
            let run = self.store.get(&key).await?.expect("the key was listed");
            let run: Run = serde_json::from_slice(&run).expect("a run");
            if run.state.ended() && event.action == format!("updates.run.{}", run.state.as_str()) {
                self.late.lock().unwrap().push(event.action.clone());
            }
        }
        self.store.record(event).await
    }

    async fn recent(&self, limit: usize) -> ProviderResult<Vec<AuditEvent>> {
        self.store.recent(limit).await
    }
}

#[tokio::test]
async fn the_end_of_a_run_is_in_the_audit_log_before_the_run_reads_as_ended() {
    for (health, end) in [
        (healthy(), RunState::Succeeded),
        (broken(), RunState::Restored),
    ] {
        let world = World::new(&image("1.0.0", Some(A)));
        world
            .lab
            .health
            .lock()
            .unwrap()
            .insert(image("1.0.1", Some(B)), health);
        let told = Arc::new(Told {
            store: world.store.clone(),
            late: Mutex::default(),
        });
        let updates = world.updates_told_to(settings(true), None, told.clone());
        updates.scan().await.unwrap();
        updates.apply_now(&operator(), &site()).await.unwrap();
        assert_eq!(until_ended(&updates).await.state, end);
        assert!(told.late.lock().unwrap().is_empty(), "{:?}", told.late);
        let audit = world.audit().await;
        let ends = format!("updates.run.{}", end.as_str());
        assert_eq!(audit.iter().filter(|e| e.action == ends).count(), 1);
    }
}

#[tokio::test]
async fn an_update_is_applied_pinned_and_checked() {
    let world = World::new(&image("1.0.0", Some(A)));
    let updates = world.updates(settings(true), None);
    updates.scan().await.unwrap();
    let planned = updates.apply_now(&operator(), &site()).await.unwrap();
    assert_eq!(planned.to, image("1.0.1", Some(B)));
    let run = until_ended(&updates).await;
    assert_eq!(run.state, RunState::Succeeded, "{run:?}");
    assert_eq!(world.lab.current(), image("1.0.1", Some(B)));
    assert_eq!(run.before, Some(healthy()));
    let audit = world.audit().await;
    for action in [
        "updates.apply",
        "updates.run.planned",
        "updates.run.checked",
        "updates.run.applying",
        "updates.run.verifying",
        "updates.run.succeeded",
    ] {
        assert!(
            audit.iter().any(|e| e.action == action),
            "{action} is audited"
        );
    }
    // Return to the previous version.
    updates.scan().await.unwrap();
    updates.restore_now(&operator(), &site()).await.unwrap();
    let back = until_ended(&updates).await;
    assert_eq!(back.state, RunState::Succeeded);
    assert_eq!(world.lab.current(), image("1.0.0", Some(A)));
}

#[tokio::test]
async fn what_got_worse_is_put_back_and_the_window_stops() {
    let world = World::new(&image("1.0.0", Some(A)));
    world.lab.health.lock().unwrap().insert(
        image("1.0.1", Some(B)),
        ItemHealth {
            ready: 1,
            desired: 2,
            rolled_out: false,
            failing: true,
            restarts: 0,
        },
    );
    let updates = world.updates(settings(true), None);
    updates.scan().await.unwrap();
    updates.apply_now(&operator(), &site()).await.unwrap();
    let run = until_ended(&updates).await;
    assert_eq!(run.state, RunState::Restored, "{run:?}");
    assert_eq!(world.lab.current(), image("1.0.0", Some(A)));
    assert_eq!(
        *world.lab.applied.lock().unwrap(),
        [image("1.0.1", Some(B)), image("1.0.0", Some(A))]
    );
    let overview = updates.overview().await.unwrap();
    assert!(overview.stopped.unwrap().contains("restored"));
    // Nothing else is applied in the window until an operator resumes.
    world.clock.set(1_798_945_200 + 60);
    updates.tick().await;
    assert_eq!(world.lab.applied.lock().unwrap().len(), 2);
    updates.resume(&operator()).await.unwrap();
    assert!(updates.overview().await.unwrap().stopped.is_none());
}

#[tokio::test]
async fn what_cannot_be_put_back_is_broken() {
    let world = World::new(&image("1.0.0", Some(A)));
    let sick = ItemHealth {
        ready: 0,
        desired: 2,
        rolled_out: false,
        failing: true,
        restarts: 0,
    };
    {
        let mut health = world.lab.health.lock().unwrap();
        health.insert(image("1.0.1", Some(B)), sick);
    }
    let updates = world.updates(settings(true), None);
    updates.scan().await.unwrap();
    // The old version breaks as well once it is put back.
    world
        .lab
        .health
        .lock()
        .unwrap()
        .insert(image("1.0.0", Some(A)), healthy());
    let status = updates.item(&site()).await.unwrap();
    let lab = world.lab.clone();
    let task = tokio::spawn({
        let updates = updates.clone();
        async move { updates.update(&status, Trigger::Night).await }
    });
    // Once applied, the previous version will not come back healthy.
    for _ in 0..2000 {
        if !lab.applied.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    lab.health
        .lock()
        .unwrap()
        .insert(image("1.0.0", Some(A)), sick);
    let run = task.await.unwrap().unwrap();
    assert_eq!(run.state, RunState::Broken, "{run:?}");
    assert!(updates.overview().await.unwrap().stopped.is_some());
}

#[tokio::test]
async fn nothing_starts_in_an_unhealthy_lab() {
    let world = World::new(&image("1.0.0", Some(A)));
    let updates = world.updates(settings(true), Some(Arc::new(Sick("an alert is firing"))));
    updates.scan().await.unwrap();
    updates.apply_now(&operator(), &site()).await.unwrap();
    let run = until_ended(&updates).await;
    assert_eq!(run.state, RunState::Skipped);
    assert!(run.detail.unwrap().contains("an alert is firing"));
    assert!(world.lab.applied.lock().unwrap().is_empty());
    assert!(
        updates.overview().await.unwrap().stopped.is_none(),
        "a skip is not a failure"
    );
}

#[tokio::test]
async fn an_unhealthy_item_is_not_touched() {
    let world = World::new(&image("1.0.0", Some(A)));
    world.lab.health.lock().unwrap().insert(
        image("1.0.0", Some(A)),
        ItemHealth {
            ready: 1,
            desired: 2,
            rolled_out: true,
            failing: false,
            restarts: 0,
        },
    );
    let updates = world.updates(settings(true), None);
    updates.scan().await.unwrap();
    updates.apply_now(&operator(), &site()).await.unwrap();
    assert_eq!(until_ended(&updates).await.state, RunState::Skipped);
    assert!(world.lab.applied.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_stateful_item_without_a_snapshot_is_refused() {
    let world = World::new(&image("1.0.0", Some(A)));
    world.lab.traits.lock().unwrap().stateful = true;
    let updates = world.updates(settings(true), None);
    let scan = updates.scan().await.unwrap();
    assert_eq!(scan.items[0].decision.why, Why::NoSnapshot);
    updates.apply_now(&operator(), &site()).await.unwrap();
    let run = until_ended(&updates).await;
    assert_eq!(run.state, RunState::Skipped);
    assert!(run.detail.unwrap().contains("snapshot"));
    assert!(world.lab.applied.lock().unwrap().is_empty());
    // A rule may allow it.
    let mut allowed = settings(true);
    allowed.rules.push(paapeos_core::updates::settings::Rule {
        pattern: "image:cluster/web/*".into(),
        without_snapshot: Some(true),
        ..Default::default()
    });
    let updates = world.updates(allowed, None);
    updates.scan().await.unwrap();
    updates.apply_now(&operator(), &site()).await.unwrap();
    assert_eq!(until_ended(&updates).await.state, RunState::Succeeded);
}

#[tokio::test]
async fn a_stateful_item_changes_only_after_its_snapshot() {
    let without = |mut settings: UpdatesSettings| {
        settings.rules.push(paapeos_core::updates::settings::Rule {
            pattern: "image:cluster/web/*".into(),
            without_snapshot: Some(true),
            ..Default::default()
        });
        settings
    };
    let cases = [
        (Ok("data-1"), settings(true), RunState::Succeeded),
        (Err("no driver"), settings(true), RunState::Failed),
        // The owner said it may go without one.
        (
            Err("no driver"),
            without(settings(true)),
            RunState::Succeeded,
        ),
    ];
    for (takes, settings, state) in cases {
        let mut world = World::new(&image("1.0.0", Some(A)));
        world.lab.traits.lock().unwrap().stateful = true;
        world.snapshots = vec![Arc::new(Takes(takes))];
        let updates = world.updates(settings, None);
        updates.scan().await.unwrap();
        updates.apply_now(&operator(), &site()).await.unwrap();
        let run = until_ended(&updates).await;
        assert_eq!(run.state, state, "{run:?}");
        assert_eq!(run.snapshot.as_deref(), takes.ok());
        assert_eq!(
            run.detail.is_some_and(|d| d.contains("no driver")),
            takes.is_err()
        );
        assert_eq!(
            world.lab.applied.lock().unwrap().is_empty(),
            state == RunState::Failed
        );
    }
}

#[tokio::test]
async fn what_changed_while_the_snapshot_was_taken_is_not_written_over() {
    // Also when it failed and the update may go without one.
    for takes in [Ok("data-1"), Err("not ready in time")] {
        let mut world = World::new(&image("1.0.0", Some(A)));
        world.lab.traits.lock().unwrap().stateful = true;
        let theirs = image("2.0.0", Some(C));
        let meanwhile = Meanwhile(world.lab.clone(), theirs.clone(), Takes(takes));
        world.snapshots = vec![Arc::new(meanwhile)];
        let mut settings = settings(true);
        settings.rules.push(paapeos_core::updates::settings::Rule {
            pattern: "image:cluster/web/*".into(),
            without_snapshot: Some(true),
            ..Default::default()
        });
        let updates = world.updates(settings, None);
        updates.scan().await.unwrap();
        updates.apply_now(&operator(), &site()).await.unwrap();
        let run = until_ended(&updates).await;
        assert_eq!(run.state, RunState::Skipped, "{run:?}");
        assert!(run.detail.unwrap().contains("not what was scanned"));
        assert!(world.lab.applied.lock().unwrap().is_empty());
        assert_eq!(world.lab.current(), theirs);
    }
}

#[tokio::test]
async fn the_window_applies_once_and_the_night_only_what_is_urgent() {
    let world = World::new(&image("1.0.0", Some(A)));
    let updates = world.updates(settings(true), None);
    updates.scan().await.unwrap();
    // A night: nothing urgent, nothing applied.
    world.clock.set(NOON + 16 * 3600 + 60); // Friday 02:01
    updates.tick().await;
    assert!(world.lab.applied.lock().unwrap().is_empty());
    // The window: applied once.
    world.clock.set(1_798_945_200 + 60);
    updates.tick().await;
    assert_eq!(world.lab.applied.lock().unwrap().len(), 1);
    assert_eq!(world.runs(&updates).await[0].trigger, Trigger::Window);
    // Its scan is a day old in a later tick; the change it made is not
    // made again in the same window.
    updates.tick().await;
    assert_eq!(world.lab.applied.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn read_only_refuses_and_viewers_are_refused_once_audited() {
    let world = World::new(&image("1.0.0", Some(A)));
    let updates = world.updates(settings(false), None);
    updates.scan().await.unwrap();
    let refusal = updates.apply_now(&operator(), &site()).await.unwrap_err();
    assert_eq!(refusal.kind, RefusalKind::ReadOnly);
    let viewer = Principal {
        name: "bo".into(),
        role: Role::Viewer,
    };
    let refusal = updates.pin(&viewer, &site(), true).await.unwrap_err();
    assert_eq!(refusal.kind, RefusalKind::Forbidden);
    let audit = world.audit().await;
    assert!(audit
        .iter()
        .any(|e| e.action == "updates.pin" && e.actor == "bo"));
    // Choices work read-only, and change the decision at once.
    updates.pin(&operator(), &site(), true).await.unwrap();
    assert_eq!(
        updates.item(&site()).await.unwrap().decision.why,
        Why::Pinned
    );
    updates.pin(&operator(), &site(), false).await.unwrap();
    updates.skip(&operator(), &site()).await.unwrap();
    assert_eq!(
        updates.item(&site()).await.unwrap().decision.why,
        Why::Skipped
    );
    updates.postpone(&operator(), &site(), 7).await.unwrap();
    assert_eq!(
        updates.item(&site()).await.unwrap().decision.why,
        Why::Postponed
    );
    let off = world.updates(UpdatesSettings::default(), None);
    assert_eq!(off.scan().await.unwrap_err().kind, RefusalKind::Disabled);
}

#[tokio::test]
async fn the_schedule_is_chosen_and_checked() {
    let world = World::new(&image("1.0.0", Some(A)));
    let updates = world.updates(settings(false), None);
    updates.scan().await.unwrap();
    let window = Window {
        week: 5,
        weekday: paapeos_core::updates::settings::Weekday::Sat,
        start: "01:00".into(),
        hours: 2,
    };
    let overview = updates
        .set_schedule(&operator(), Some(window.clone()), None)
        .await
        .unwrap();
    // The last Saturday of December 2026 is the 26th.
    assert_eq!(
        time::rfc3339(overview.window.unwrap().0),
        "2026-12-26T01:00:00Z"
    );
    assert_eq!(
        updates.item(&site()).await.unwrap().next,
        overview.window.map(|w| w.0)
    );
    let wrong = Window {
        start: "1am".into(),
        ..window
    };
    assert_eq!(
        updates
            .set_schedule(&operator(), Some(wrong), None)
            .await
            .unwrap_err()
            .kind,
        RefusalKind::Invalid
    );
}

// ---- crash points ---------------------------------------------------------

/// Runs an update until it hangs where the lab says, then drops it, as a
/// server that died there; answers the use case a restarted server builds.
async fn crash_at(world: &World, hang: &AtomicBool) -> Arc<Updates> {
    let updates = world.updates(settings(true), None);
    updates.scan().await.unwrap();
    let status = updates.item(&site()).await.unwrap();
    hang.store(true, Ordering::SeqCst);
    let task = tokio::spawn({
        let updates = updates.clone();
        async move { updates.update(&status, Trigger::Window).await }
    });
    until_reached(&world.lab, 1).await;
    task.abort();
    let _ = task.await;
    world.lab.hang_before_apply.store(false, Ordering::SeqCst);
    world.lab.hang_after_apply.store(false, Ordering::SeqCst);
    world.updates(settings(true), None)
}

#[tokio::test]
async fn a_crash_before_the_change_ends_failed_with_nothing_changed() {
    let world = World::new(&image("1.0.0", Some(A)));
    let restarted = crash_at(&world, &world.lab.hang_before_apply).await;
    let left = world.runs(&restarted).await;
    assert_eq!(
        left[0].state,
        RunState::Applying,
        "the journal says where it stopped"
    );
    assert_eq!(restarted.recover().await.unwrap(), 1);
    let run = until_ended(&restarted).await;
    assert_eq!(run.state, RunState::Failed);
    assert_eq!(world.lab.current(), image("1.0.0", Some(A)));
    assert!(world.lab.applied.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_crash_after_the_change_verifies_it() {
    let world = World::new(&image("1.0.0", Some(A)));
    let restarted = crash_at(&world, &world.lab.hang_after_apply).await;
    assert_eq!(restarted.recover().await.unwrap(), 1);
    let run = until_ended(&restarted).await;
    assert_eq!(run.state, RunState::Succeeded);
    assert_eq!(world.lab.current(), image("1.0.1", Some(B)));
    assert_eq!(
        restarted.recover().await.unwrap(),
        0,
        "nothing is left unfinished"
    );
}

#[tokio::test]
async fn a_crash_after_a_bad_change_puts_it_back() {
    let world = World::new(&image("1.0.0", Some(A)));
    world.lab.health.lock().unwrap().insert(
        image("1.0.1", Some(B)),
        ItemHealth {
            ready: 0,
            desired: 2,
            rolled_out: false,
            failing: true,
            restarts: 0,
        },
    );
    let restarted = crash_at(&world, &world.lab.hang_after_apply).await;
    restarted.recover().await.unwrap();
    let run = until_ended(&restarted).await;
    assert_eq!(run.state, RunState::Restored);
    assert_eq!(world.lab.current(), image("1.0.0", Some(A)));
}

#[tokio::test]
async fn a_crash_while_putting_back_puts_back_again() {
    let world = World::new(&image("1.0.0", Some(A)));
    world.lab.health.lock().unwrap().insert(
        image("1.0.1", Some(B)),
        ItemHealth {
            ready: 0,
            desired: 2,
            rolled_out: false,
            failing: true,
            restarts: 0,
        },
    );
    let updates = world.updates(settings(true), None);
    updates.scan().await.unwrap();
    let status = updates.item(&site()).await.unwrap();
    let task = tokio::spawn({
        let updates = updates.clone();
        async move { updates.update(&status, Trigger::Window).await }
    });
    // Hang in the second apply: putting the previous version back.
    for _ in 0..2000 {
        if world.lab.applied.lock().unwrap().len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    world.lab.hang_before_apply.store(true, Ordering::SeqCst);
    until_reached(&world.lab, 1).await;
    task.abort();
    let _ = task.await;
    world.lab.hang_before_apply.store(false, Ordering::SeqCst);
    let restarted = world.updates(settings(true), None);
    assert_eq!(world.runs(&restarted).await[0].state, RunState::Restoring);
    restarted.recover().await.unwrap();
    assert_eq!(until_ended(&restarted).await.state, RunState::Restored);
    assert_eq!(world.lab.current(), image("1.0.0", Some(A)));
}

#[tokio::test]
async fn a_change_made_by_someone_else_meanwhile_is_put_back_to_what_the_run_found() {
    let world = World::new(&image("1.0.0", Some(A)));
    let restarted = crash_at(&world, &world.lab.hang_before_apply).await;
    *world.lab.current.lock().unwrap() = image("2.0.0", Some(C));
    restarted.recover().await.unwrap();
    assert_eq!(until_ended(&restarted).await.state, RunState::Restored);
    assert_eq!(world.lab.current(), image("1.0.0", Some(A)));
}

#[tokio::test]
async fn healthy_once_is_not_enough_when_its_containers_keep_restarting() {
    let world = World::new(&image("1.0.0", Some(A)));
    world
        .lab
        .crashing
        .lock()
        .unwrap()
        .insert(image("1.0.1", Some(B)));
    let updates = world.updates(settings(true), None);
    updates.scan().await.unwrap();
    updates.apply_now(&operator(), &site()).await.unwrap();
    let run = until_ended(&updates).await;
    assert_eq!(run.state, RunState::Restored, "{run:?}");
    assert!(run.detail.unwrap().contains("restarted"));
    assert_eq!(world.lab.current(), image("1.0.0", Some(A)));
}

#[tokio::test]
async fn an_ordered_start_is_refused_and_paapeos_itself_only_for_a_person() {
    let world = World::new(&image("1.0.0", Some(A)));
    world.lab.traits.lock().unwrap().caution = Some(paapeos_core::updates::Caution::OrderedStart);
    let updates = world.updates(settings(true), None);
    let scan = updates.scan().await.unwrap();
    assert_eq!(scan.items[0].decision.why, Why::OrderedStart);
    updates.apply_now(&operator(), &site()).await.unwrap();
    let run = until_ended(&updates).await;
    assert_eq!(run.state, RunState::Skipped);
    assert!(run.detail.unwrap().contains("one after the other"));
    assert!(world.lab.applied.lock().unwrap().is_empty());
    // paapeOS's own workload: never at night or in the window.
    world.lab.traits.lock().unwrap().caution = Some(paapeos_core::updates::Caution::RunsPaapeos);
    let status = {
        updates.scan().await.unwrap();
        updates.item(&site()).await.unwrap()
    };
    assert_eq!(status.decision.why, Why::RunsPaapeos);
    let run = updates.update(&status, Trigger::Window).await.unwrap();
    assert_eq!(run.state, RunState::Skipped);
    assert!(world.lab.applied.lock().unwrap().is_empty());
    // A person may.
    updates.apply_now(&operator(), &site()).await.unwrap();
    let run = until_ended(&updates).await;
    assert_eq!(run.state, RunState::Succeeded, "{run:?}");
}

fn broken() -> ItemHealth {
    ItemHealth {
        ready: 0,
        desired: 2,
        rolled_out: false,
        failing: true,
        restarts: 0,
    }
}

#[tokio::test]
async fn an_unpinned_tag_is_put_back_at_the_digest_it_ran_and_the_version_skipped() {
    let world = World::new(&image("1.0.0", None));
    *world.lab.running.lock().unwrap() = Some(A.to_string());
    world
        .lab
        .health
        .lock()
        .unwrap()
        .insert(image("1.0.1", Some(B)), broken());
    let updates = world.updates(settings(true), None);
    updates.scan().await.unwrap();
    updates.apply_now(&operator(), &site()).await.unwrap();
    let run = until_ended(&updates).await;
    assert_eq!(run.state, RunState::Restored, "{run:?}");
    // Not the tag, which may point at something else now.
    assert_eq!(world.lab.current(), image("1.0.0", Some(A)));
    let status = updates.item(&site()).await.unwrap();
    assert_eq!(status.prefs.skipped, ["1.0.1"]);
    assert_eq!(status.decision.why, Why::Skipped);
}

#[tokio::test]
async fn a_moment_of_trouble_does_not_end_an_undo_or_a_recovery_as_broken() {
    let world = World::new(&image("1.0.0", Some(A)));
    world
        .lab
        .health
        .lock()
        .unwrap()
        .insert(image("1.0.1", Some(B)), broken());
    *world.lab.fail_target.lock().unwrap() = Some((image("1.0.0", Some(A)), 3));
    let updates = world.updates(settings(true), None);
    updates.scan().await.unwrap();
    updates.apply_now(&operator(), &site()).await.unwrap();
    let run = until_ended(&updates).await;
    assert_eq!(run.state, RunState::Restored, "{run:?}");
    assert_eq!(world.lab.current(), image("1.0.0", Some(A)));
    // After a power cut, the cluster's API answers late.
    let world = World::new(&image("1.0.0", Some(A)));
    let restarted = crash_at(&world, &world.lab.hang_after_apply).await;
    world.lab.fail_current.store(4, Ordering::SeqCst);
    restarted.recover().await.unwrap();
    let run = until_ended(&restarted).await;
    assert_eq!(run.state, RunState::Succeeded, "{run:?}");
}

#[tokio::test]
async fn returning_is_not_held_by_the_health_of_the_lab_and_skips_the_version() {
    let world = World::new(&image("1.0.0", Some(A)));
    let updates = world.updates(settings(true), None);
    updates.scan().await.unwrap();
    updates.apply_now(&operator(), &site()).await.unwrap();
    assert_eq!(until_ended(&updates).await.state, RunState::Succeeded);
    // The new version turns out bad later, and an alert fires.
    world.lab.health.lock().unwrap().insert(
        image("1.0.1", Some(B)),
        ItemHealth {
            ready: 1,
            desired: 2,
            rolled_out: true,
            failing: false,
            restarts: 0,
        },
    );
    let sick = world.updates(settings(true), Some(Arc::new(Sick("a critical alert"))));
    sick.scan().await.unwrap();
    sick.restore_now(&operator(), &site()).await.unwrap();
    let run = until_ended(&sick).await;
    assert_eq!(run.state, RunState::Succeeded, "{run:?}");
    assert_eq!(world.lab.current(), image("1.0.0", Some(A)));
    sick.scan().await.unwrap();
    assert_eq!(sick.item(&site()).await.unwrap().decision.why, Why::Skipped);
}

#[tokio::test]
async fn a_choice_made_during_a_scan_or_before_a_window_holds() {
    let world = World::new(&image("1.0.0", Some(A)));
    let updates = world.updates(settings(true), None);
    let pinned = serde_json::to_vec(&paapeos_core::updates::policy::ItemPrefs {
        pinned: true,
        ..Default::default()
    })
    .unwrap();
    let key = format!("updates.prefs/{}", site());
    *world.lab.on_tags.lock().unwrap() = Some((world.store.clone(), key.clone(), pinned));
    updates.scan().await.unwrap();
    assert_eq!(
        updates.item(&site()).await.unwrap().decision.why,
        Why::Pinned,
        "the pin made while the scan ran is kept"
    );
    // A pin lands after the scan, without deciding again: the window still
    // holds back.
    world.store.delete(&key).await.unwrap();
    updates.scan().await.unwrap();
    assert_eq!(
        updates.item(&site()).await.unwrap().decision.when,
        When::Window
    );
    let skipped = serde_json::to_vec(&paapeos_core::updates::policy::ItemPrefs {
        skipped: vec!["1.0.1".into()],
        ..Default::default()
    })
    .unwrap();
    world.store.put(&key, skipped).await.unwrap();
    world.clock.set(1_798_945_200 + 60);
    updates.tick().await;
    assert!(world.lab.applied.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_short_name_is_the_same_image_as_its_full_one() {
    // The cluster writes `lab/site:1.0.0`; the inventory reads it as
    // `docker.io/lab/site:1.0.0`.
    let world = World::new("lab/site:1.0.0");
    *world.lab.running.lock().unwrap() = Some(A.to_string());
    let updates = world.updates(settings(true), None);
    updates.scan().await.unwrap();
    updates.apply_now(&operator(), &site()).await.unwrap();
    let run = until_ended(&updates).await;
    assert_eq!(run.state, RunState::Succeeded, "{run:?}");
    // A crash before the change, with the short name still in the cluster:
    // nothing was changed, so nothing is put back.
    let world = World::new("lab/site:1.0.0");
    let restarted = crash_at(&world, &world.lab.hang_before_apply).await;
    restarted.recover().await.unwrap();
    let run = until_ended(&restarted).await;
    assert_eq!(run.state, RunState::Failed, "{run:?}");
    assert_eq!(world.lab.current(), "lab/site:1.0.0");
}

/// Reads images' contents, counting how often.
#[derive(Default)]
struct Contents {
    reads: Mutex<Vec<String>>,
}

#[async_trait]
impl ImageContents for Contents {
    async fn packages(
        &self,
        _: &ImageRef,
        digest: &str,
    ) -> Result<paapeos_core::updates::packages::PackageReport, paapeos_core::updates::Coverage>
    {
        self.reads.lock().unwrap().push(digest.to_string());
        Ok(paapeos_core::updates::packages::PackageReport::default())
    }
}

#[tokio::test]
async fn an_images_contents_are_read_once_per_digest_and_forgotten_when_unused() {
    let world = World::new(&image("1.0.0", Some(A)));
    let contents = Arc::new(Contents::default());
    let mut with_contents = settings(false);
    with_contents.sources.image_contents = true;
    let make = || {
        Arc::new(Updates::new(
            with_contents.clone(),
            Adapters {
                inventories: vec![("cluster".into(), world.lab.clone() as Arc<dyn Inventory>)],
                registry: Some(world.lab.clone()),
                contents: Some(contents.clone()),
                ..Adapters::default()
            },
            world.store.clone(),
            world.store.clone(),
            world.clock.clone(),
        ))
    };
    make().scan().await.unwrap();
    make().scan().await.unwrap();
    assert_eq!(
        *contents.reads.lock().unwrap(),
        [A],
        "a second scan, even by a restarted server, reads nothing again"
    );
    *world.lab.current.lock().unwrap() = image("2.0.0", Some(C));
    // What an earlier reader kept of an image is not what this one reads.
    let old = format!("updates.contents/{C}");
    world.store.put(&old, b"{}".to_vec()).await.unwrap();
    make().scan().await.unwrap();
    assert_eq!(*contents.reads.lock().unwrap(), [A, C]);
    let kept = world.store.keys("updates.contents/").await.unwrap();
    assert_eq!(kept, [format!("updates.contents/v2/{C}")]);
}

/// The view of `ana` of a server whose updates are `updates`, where she is
/// granted `may` of the cluster the item runs in.
fn seen_by_ana(updates: &Arc<Updates>, may: &str) -> crate::Service {
    let rules = format!("[services.cluster]\npeople = {{ ana = \"{may}\" }}\n");
    let house = Arc::new(
        crate::Service::new(
            crate::Providers::default(),
            Vec::new(),
            Duration::from_secs(1),
        )
        .with_updates(updates.clone())
        .with_access(toml::from_str(&rules).unwrap()),
    );
    let ana = operator();
    house.viewed(&house.visible_to(&paapeos_core::access::Subject::person(&ana)))
}

/// The rule of the service that runs an item says who changes it, whatever
/// their role, and the item's page offers exactly what would be accepted.
#[tokio::test]
async fn a_rule_says_who_updates_what_a_service_runs() {
    use paapeos_core::access::Subject;
    let world = World::new(&image("1.0.0", Some(A)));
    let updates = world.updates(settings(true), None);
    updates.scan().await.unwrap();
    let rules = "[services.cluster.people]\n\
         bo = \"operate\"\nvi = \"operate\"\nben = \"operate\"\n\
         cy = \"read\"\ncia = \"read\"\nop = \"read\"\nzoe = \"none\"\n\
         eva = { may = \"operate\", only = [\"media\"] }\n\
         [apps.wiki.people]\nbo = \"operate\"\n";
    let house = Arc::new(
        crate::Service::new(
            crate::Providers::default(),
            Vec::new(),
            Duration::from_secs(1),
        )
        .with_updates(updates.clone())
        .with_access(toml::from_str(rules).unwrap()),
    );
    let item = site().to_string();
    let elsewhere = item.replace("cluster", "edge");
    assert_ne!(item, elsewhere);
    let i18n = paapeos_core::presentation::i18n::I18n::load().unwrap();
    let (role, forbidden) = (Some("role operator"), Some("[access]"));
    for (name, as_, needs) in [
        ("bo", Role::Member, None),
        ("vi", Role::Viewer, None),
        ("cy", Role::Member, role),
        ("cia", Role::Viewer, role),
        ("op", Role::Operator, forbidden),
        ("eva", Role::Member, role),
        ("di", Role::Member, role),
        // Hidden is not there.
        ("zoe", Role::Operator, Some("")),
    ] {
        let who = Principal {
            name: name.into(),
            role: as_,
        };
        let asker = paapeos_core::people::Asker::person(who.clone());
        let view = house.viewed(&house.visible_to(&Subject::person(&who)));
        let call = |id: &'static str, arguments: serde_json::Value| {
            let request = serde_json::from_value(serde_json::json!({ "arguments": arguments }));
            let (view, asker) = (&view, &asker);
            async move {
                view.call(asker, id, request.unwrap(), None, "en")
                    .await
                    .map_err(|error| error.body.needs.unwrap_or_default())
            }
        };
        for (id, mut arguments) in [
            ("updates_postpone", serde_json::json!({ "days": 1 })),
            ("updates_postpone", serde_json::json!({ "days": 0 })),
            ("updates_pin", serde_json::json!({ "pinned": true })),
            ("updates_pin", serde_json::json!({ "pinned": false })),
            ("updates_auto", serde_json::json!({ "auto": "rules" })),
        ] {
            arguments["item"] = item.clone().into();
            let answer = call(id, arguments.clone()).await;
            let what = format!("{name} {as_:?} {id}");
            assert_eq!(answer.err().as_deref(), needs, "{what}");
            // Neither what another service runs, nor the app of a rule: an
            // app is changed by who administers the server.
            if id == "updates_auto" && !as_.may_act() {
                for other in [elsewhere.as_str(), "app:apps/hand/wiki"] {
                    arguments["item"] = other.into();
                    let refused = call(id, arguments.clone()).await.err();
                    assert_eq!(refused.as_deref(), role, "{what} {other}");
                }
            }
        }
        for id in ["updates_scan", "updates_resume"] {
            let refused = call(id, serde_json::json!({})).await.err();
            assert_eq!(refused.is_some(), !as_.may_act(), "{name} {id}");
        }
        let tx = crate::screens::Texts {
            i18n: &i18n,
            lang: paapeos_core::presentation::i18n::Lang::En,
            site: "lab",
            adapters: &[],
            caller: Some(&who),
            asker: &asker,
        };
        let screen = view.updates_item_screen(&item, &tx).await.unwrap();
        let screen = serde_json::to_string(&screen).unwrap();
        let list = serde_json::to_string(&view.updates_screen(&tx).await).unwrap();
        for button in [
            "updates_apply",
            "updates_postpone",
            "updates_skip",
            "updates_pin",
            "updates_auto",
        ] {
            assert_eq!(screen.contains(button), needs.is_none(), "{name} {button}");
        }
        assert_eq!(list.contains("updates_apply"), needs.is_none(), "{name}");
        assert_eq!(list.contains("updates_schedule"), as_.may_act(), "{name}");
    }

    // The change itself, by a member, and back.
    let ben = Principal {
        name: "ben".into(),
        role: Role::Member,
    };
    let asker = paapeos_core::people::Asker::person(ben.clone());
    let view = house.viewed(&house.visible_to(&Subject::person(&ben)));
    for (id, version) in [
        ("updates_apply", image("1.0.1", Some(B))),
        ("updates_restore", image("1.0.0", Some(A))),
    ] {
        let request = serde_json::json!({ "arguments": { "item": item } });
        let request = serde_json::from_value(request).unwrap();
        view.call(&asker, id, request, None, "en").await.unwrap();
        let run = until_ended(&updates).await;
        assert_eq!(run.state, RunState::Succeeded, "{run:?}");
        assert_eq!(world.lab.current(), version, "{id}");
        updates.scan().await.unwrap();
    }
    let audit = world.audit().await;
    assert!(audit
        .iter()
        .any(|event| event.action == "updates.apply" && event.actor == "ben"));
}

#[tokio::test]
async fn an_item_of_a_hidden_service_is_neither_shown_nor_changed() {
    let world = World::new(&image("1.0.0", Some(A)));
    let updates = world.updates(settings(true), None);
    updates.scan().await.unwrap();
    updates.apply_now(&operator(), &site()).await.unwrap();
    until_ended(&updates).await;
    updates
        .change_meta(|meta| meta.stopped = Some(format!("run 1 broken on {}: why", site())))
        .await
        .unwrap();
    let before = world.audit().await.len();
    let refused = |view: crate::Service, id: &'static str| async move {
        let mut request = serde_json::json!({"arguments": {"item": site().to_string()}});
        if id == "updates_pin" {
            request["arguments"]["pinned"] = true.into();
        }
        let request = serde_json::from_value(request).unwrap();
        let ana = paapeos_core::people::Asker::person(operator());
        let called = view.call(&ana, id, request, None, "en").await;
        serde_json::to_value(called.unwrap_err().body).unwrap()
    };

    let hidden = seen_by_ana(&updates, "none");
    let overview = hidden.updates_overview(None).await.unwrap();
    let text = serde_json::to_string(&overview).unwrap();
    assert!(overview.enabled && overview.stopped.is_some());
    assert!(!text.contains("cluster"), "{text}");
    assert!(hidden
        .updates_runs(None, None, 10)
        .await
        .unwrap()
        .is_empty());

    let shown = seen_by_ana(&updates, "read");
    let overview = shown.updates_overview(None).await.unwrap();
    assert!(!overview.scan.unwrap().items[0].appliable);
    assert!(overview.stopped.unwrap().contains("site"));
    assert_eq!(shown.updates_runs(None, None, 10).await.unwrap().len(), 1);

    for id in ["updates_apply", "updates_restore", "updates_pin"] {
        let error = refused(seen_by_ana(&updates, "read"), id).await;
        assert_eq!(error["kind"], "forbidden", "{id}: {error}");
        let error = refused(seen_by_ana(&updates, "none"), id).await;
        assert_eq!(error["kind"], "not_found", "{id}: {error}");
    }
    let audit = world.audit().await;
    assert_eq!(audit.len(), before + 6);
    assert!(audit[..6]
        .iter()
        .all(|event| matches!(event.outcome, AuditOutcome::Refused(_))));
    assert!(audit.iter().any(|event| event.action == "updates.pin"));
    assert_eq!(updates.runs(None, 10).await.unwrap().len(), 1);
    let whole = seen_by_ana(&updates, "operate");
    assert_eq!(whole.updates_runs(None, None, 10).await.unwrap().len(), 1);
    assert!(whole.may_update(&operator(), "x", &site()).await.is_ok());
}

/// Images of a system with `openssl` and a library, of which the newer one
/// has a file that was not read.
struct PartlyRead;

#[async_trait]
impl ImageContents for PartlyRead {
    async fn packages(
        &self,
        _: &ImageRef,
        digest: &str,
    ) -> Result<paapeos_core::updates::packages::PackageReport, Coverage> {
        use paapeos_core::updates::packages::{Ecosystem, Package, PackageReport};
        let newer = digest != A;
        let package = |name: &str, ecosystem| Package {
            name: name.into(),
            version: if newer { "2" } else { "1" }.into(),
            source: None,
            ecosystem,
        };
        Ok(PackageReport {
            format: "dpkg".into(),
            packages: vec![
                package("openssl", None),
                package("left-pad", Some(Ecosystem::Node)),
            ],
            unread: newer.then(|| "1 file(s) not read".into()),
            ..PackageReport::default()
        })
    }
}

/// Knows an advisory on version 1 of everything.
struct OldIsVulnerable;

#[async_trait]
impl Advisories for OldIsVulnerable {
    async fn affecting(&self, queries: &[PackageQuery]) -> ProviderResult<Vec<Option<Found>>> {
        let advisory = |q: &PackageQuery| Advisory {
            id: format!("TEST-{}", q.name),
            package: q.name.clone(),
            aliases: Vec::new(),
            summary: String::new(),
            severity: Severity::High,
            fixed: Vec::new(),
            url: None,
            exploited: None,
            epss: None,
        };
        Ok(queries
            .iter()
            .map(|q| {
                Some(Found {
                    advisories: (q.version == "1")
                        .then(|| advisory(q))
                        .into_iter()
                        .collect(),
                    complete: true,
                })
            })
            .collect())
    }
}

#[tokio::test]
async fn a_file_not_read_does_not_hide_what_an_update_fixes_in_the_system() {
    let world = World::new(&image("1.0.0", Some(A)));
    let mut wanted = settings(false);
    wanted.sources.image_contents = true;
    wanted.sources.osv = true;
    let updates = Updates::new(
        wanted,
        Adapters {
            inventories: vec![("cluster".into(), world.lab.clone() as Arc<dyn Inventory>)],
            registry: Some(world.lab.clone()),
            contents: Some(Arc::new(PartlyRead)),
            advisories: Some(Arc::new(OldIsVulnerable)),
            ..Adapters::default()
        },
        world.store.clone(),
        world.store.clone(),
        world.clock.clone(),
    );
    updates.scan().await.unwrap();
    let overview = updates.overview().await.unwrap();
    let status = &overview.scan.unwrap().items[0];
    assert_eq!(status.advisories.len(), 2);
    // The library may still be in the file that was not read.
    assert_eq!(status.fixes, ["TEST-openssl"]);
}
