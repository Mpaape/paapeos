//! The updates use case against fake adapters: what a scan finds and
//! decides, applying with its checks, putting back what got worse, the
//! slots, the permissions, and every crash point of a run.

use super::*;
use paapeos_core::async_trait;
use paapeos_core::model::Role;
use paapeos_core::ports::{ManualClock, ProviderError, ProviderResult};
use paapeos_core::updates::policy::Why;
use paapeos_core::updates::run::{RunState, Trigger};
use paapeos_core::updates::version::ChangeClass;
use paapeos_core::updates::{ImageRef, Installed, InstalledItem, ItemHealth, Traits};
use paapeos_store::MemoryStore;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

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
                running: image.digest.clone(),
                image,
            },
            traits: *self.traits.lock().unwrap(),
            health: Some(healthy()),
        }])
    }
}

#[async_trait]
impl Registry for Lab {
    async fn tags(&self, _: &ImageRef) -> ProviderResult<Vec<String>> {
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
        Ok(self.current())
    }

    async fn apply(&self, _: &ItemRef, target: &str) -> ProviderResult<()> {
        if self.hang_before_apply.load(Ordering::SeqCst) {
            self.hang().await;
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
}

impl World {
    fn new(current: &str) -> World {
        World {
            lab: Lab::new(current),
            store: Arc::new(MemoryStore::default()),
            clock: Arc::new(ManualClock::new(NOON)),
        }
    }

    /// A use case over the same lab and store: what a restarted server
    /// would build.
    fn updates(&self, settings: UpdatesSettings, lab: Option<Arc<dyn LabHealth>>) -> Arc<Updates> {
        let adapters = Adapters {
            inventories: vec![("cluster".into(), self.lab.clone() as Arc<dyn Inventory>)],
            registry: Some(self.lab.clone()),
            updaters: vec![self.lab.clone()],
            lab,
            ..Adapters::default()
        };
        Arc::new(
            Updates::new(
                settings,
                adapters,
                self.store.clone(),
                self.store.clone(),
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
