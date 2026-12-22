//! Apps from an index (ADR 59), over the real apps' use cases: adding and
//! removing an index, installing what one lists, and an update applied by
//! the engine, or refused with everything as it was.

use super::*;
use crate::apps::{Apps, AppsSettings};
use crate::screens::{updates::updates as screen, Texts};
use paapeos_core::api::apps::{InstallRequest, UpdateRequest};
use paapeos_core::apps::{Grants, InstalledApp, Manifest};
use paapeos_core::model::AuditOutcome;
use paapeos_core::ports::{AppCall, AppClient, AppRequest, AppStore};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::updates::index::Index;
use paapeos_core::updates::{FileAt, IndexFailure, IndexPlace, ReadIndex, Trust};
use sha2::{Digest, Sha256};
use std::path::Path;

const HOME: &str = "https://example.org/index.json";
const MOVED: &str = "https://other.example.org/index.json";
const FINANCE: &str = include_str!("../../../../paapeos-core/src/apps/manifest/fixtures/http.toml");
const AT: &str = "http://192.0.2.40:8080";
const SERVER: &str = "0.10.0";

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The link app `id` at `version`.
fn link(id: &str, version: &str) -> String {
    format!(
        "manifest_version = 1\n[app]\nid = \"{id}\"\nversion = \"{version}\"\nname = \"App\"\nsection = \"apps\"\nicon = \"apps\"\nlevels = [\"shortcut\"]\n[entry]\nkind = \"link\"\nurl = \"https://example.org\"\n"
    )
}

/// An entry of an index: `key kind version min before`, and its manifest.
type Listed<'a> = (&'a str, &'a str);

/// Hosts of indexes and their files, which are checked as the adapter does.
#[derive(Default)]
struct Hosts {
    indexes: Mutex<BTreeMap<String, Index>>,
    files: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl Hosts {
    fn publish(&self, address: &str, id: &str, listed: &[Listed<'_>]) {
        let mut files = self.files.lock().unwrap();
        let entries: Vec<serde_json::Value> = listed
            .iter()
            .map(|(entry, manifest)| {
                let part: Vec<&str> = entry.split(' ').collect();
                let mut server = serde_json::json!({"min": part[3]});
                if part[4] != "-" {
                    server["before"] = part[4].into();
                }
                let url = format!("https://example.org/{}-{}.toml", part[0], part[2]);
                files.insert(url.clone(), manifest.as_bytes().to_vec());
                serde_json::json!({
                    "key": part[0], "kind": part[1], "name": part[0], "version": part[2],
                    "server": server,
                    "files": [{"platform": "any", "url": url, "size": manifest.len(),
                               "sha256": hex(manifest.as_bytes())}],
                })
            })
            .collect();
        let index =
            serde_json::json!({"format": 1, "id": id, "name": "Somebody's", "entries": entries});
        let index = Index::from_json(index.to_string().as_bytes()).unwrap();
        self.indexes.lock().unwrap().insert(address.into(), index);
    }

    /// Serves other bytes at every address, of the same size.
    fn spoil(&self) {
        for file in self.files.lock().unwrap().values_mut() {
            let last = file.len() - 1;
            file[last] ^= 1;
        }
    }
}

#[async_trait]
impl Indexes for Hosts {
    async fn read(&self, place: &IndexPlace) -> Result<ReadIndex, IndexFailure> {
        let IndexPlace::Other { address } = place else {
            return Err(IndexFailure::Unreachable("no releases here".into()));
        };
        let index = self.indexes.lock().unwrap().get(address).cloned();
        Ok(ReadIndex {
            index: index
                .ok_or_else(|| IndexFailure::Unreachable(format!("{address} does not answer")))?,
            address: address.clone(),
            trust: Trust::Unsigned,
        })
    }

    async fn bytes(&self, file: &FileAt) -> Result<Vec<u8>, IndexFailure> {
        let bytes = self.files.lock().unwrap()[&file.address].clone();
        let found = hex(&bytes);
        if found != file.sha256 {
            return Err(IndexFailure::Mismatch(format!(
                "its SHA-256 is {found}, and the index gives {}",
                file.sha256
            )));
        }
        Ok(bytes)
    }

    async fn save(&self, _: &FileAt, _: &Path) -> Result<(), IndexFailure> {
        unreachable!("an app's manifest is not kept as a file")
    }
}

/// The app that answers at [`AT`], by its manifest.
struct Running(String);

#[async_trait]
impl AppClient for Running {
    async fn ask(&self, call: AppCall<'_>, request: AppRequest<'_>) -> ProviderResult<Vec<u8>> {
        assert_eq!((call.endpoint, request), (AT, AppRequest::Manifest));
        Ok(serde_json::to_vec(&Manifest::from_toml(&self.0).unwrap()).unwrap())
    }

    async fn is_up(&self, _: &str, _: &paapeos_core::apps::HealthCheck) -> ProviderResult<bool> {
        Ok(true)
    }
}

struct Place {
    hosts: Arc<Hosts>,
    store: Arc<MemoryStore>,
    apps: Arc<Apps>,
    updates: Arc<Updates>,
}

/// A source of installed things that does not answer.
struct Silent;

#[async_trait]
impl Inventory for Silent {
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>> {
        std::future::pending().await
    }
}

impl Place {
    fn new() -> Place {
        Place::beside(Vec::new())
    }

    /// With `others` scanned too.
    fn beside(others: Vec<(String, Arc<dyn Inventory>)>) -> Place {
        let hosts = Arc::new(Hosts::default());
        let store = Arc::new(MemoryStore::default());
        let clock = Arc::new(ManualClock::new(NOON));
        let limit = ActionLimit {
            burst: 1000,
            window: Duration::from_secs(60),
        };
        let finance = toml::from_str(
            "id = \"finance\"\nicon = \"wallet\"\norder = 35\nnames = { en = \"Finance\", es = \"Finanzas\", pt = \"Finanças\" }\n",
        )
        .unwrap();
        let platform = AppsSettings {
            platform: paapeos_core::config::AppPlatform {
                enabled: true,
                allowed_hosts: vec!["192.0.2.40:8080".into()],
            },
            sections: paapeos_core::sections::SectionCatalog::new(vec![finance]).unwrap(),
            adapters: Vec::new(),
            services: Vec::new(),
            core: SERVER.parse().unwrap(),
            limit: Duration::from_secs(1),
            action_limit: limit,
        };
        let apps = Arc::new(
            Apps::new(store.clone(), store.clone(), clock.clone(), platform)
                .with_client(Arc::new(Running(FINANCE.to_string()))),
        );
        let mut settings = settings(true);
        settings.sources.registries = false;
        let looks = Looks::new(store.clone(), SERVER);
        let mut inventories = others;
        inventories.push(("apps".into(), Arc::new(AppsInventory::new(apps.clone()))));
        let adapters = Adapters {
            inventories,
            indexes: Some(hosts.clone()),
            updaters: vec![Arc::new(AppUpdater::new(
                apps.clone(),
                looks,
                hosts.clone(),
            ))],
            ..Adapters::default()
        };
        let updates = Updates::new(settings, adapters, store.clone(), store.clone(), clock)
            .with_version(SERVER)
            .with_limit(limit)
            .with_poll(Duration::from_millis(5));
        Place {
            hosts,
            store,
            apps,
            updates: Arc::new(updates),
        }
    }

    /// With the index `home` added, listing `listed`.
    async fn with(listed: &[Listed<'_>]) -> Place {
        let place = Place::new();
        place.hosts.publish(HOME, "home", listed);
        place.updates.index_add(&operator(), HOME).await.unwrap();
        place
    }

    async fn install(&self, key: &str, endpoint: Option<&str>) -> Result<InstalledApp, Refusal> {
        let request = IndexInstall {
            index: "home".into(),
            key: key.into(),
            endpoint: endpoint.map(str::to_string),
            service: None,
        };
        let installed = self.updates.install(&operator(), &self.apps, request).await;
        installed.map(|installed| installed.app)
    }

    async fn app(&self, id: &str) -> Option<InstalledApp> {
        let id = paapeos_core::apps::AppId::new(id).unwrap();
        self.store.app(&id).await.unwrap().map(|record| record.app)
    }

    async fn update(&self, item: &str) -> Run {
        self.updates.scan_now(&operator()).await.unwrap();
        let item: ItemRef = item.parse().unwrap();
        self.updates.apply_now(&operator(), &item).await.unwrap();
        until_ended(&self.updates).await
    }

    async fn offered(&self, item: &str) -> Option<String> {
        let status = self.updates.item(&item.parse().unwrap()).await.unwrap();
        status.candidate.map(|candidate| candidate.version)
    }

    /// The audit of `action`, oldest first, as actor and outcome.
    async fn audited(&self, action: &str) -> Vec<(String, &'static str)> {
        let mut events = self.store.recent(1000).await.unwrap();
        events.reverse();
        events
            .into_iter()
            .filter(|event| event.action == action)
            .map(|event| {
                let outcome = match event.outcome {
                    AuditOutcome::Requested => "requested",
                    AuditOutcome::Succeeded => "succeeded",
                    AuditOutcome::Refused(_) => "refused",
                    _ => "failed",
                };
                (event.actor, outcome)
            })
            .collect()
    }
}

fn viewer() -> Principal {
    Principal {
        name: "bia".into(),
        role: Role::Viewer,
    }
}

#[tokio::test]
async fn an_index_is_added_once_and_takes_nobodys_id() {
    let place = Place::with(&[("notes app 1.0.0 0.10.0 -", &link("notes", "1.0.0"))]).await;
    let view = &place.updates.overview().await.unwrap().indexes[0];
    assert_eq!(
        (view.id.as_str(), view.added, view.trust.clone()),
        ("home", true, Some(Trust::Unsigned))
    );
    assert_eq!(view.entries.len(), 1);

    place.hosts.publish(MOVED, "home", &[]);
    for id in ["paapeos", "hand"] {
        place
            .hosts
            .publish(&format!("https://{id}.example.org/index.json"), id, &[]);
    }
    for (address, kind, says) in [
        (HOME, RefusalKind::Conflict, "is here already"),
        (MOVED, RefusalKind::Conflict, "at another address"),
        (
            "https://paapeos.example.org/index.json",
            RefusalKind::Invalid,
            "cannot have the id paapeos",
        ),
        (
            "https://hand.example.org/index.json",
            RefusalKind::Invalid,
            "cannot have the id hand",
        ),
        (
            "https://nobody.example.org/index.json",
            RefusalKind::Unavailable,
            "does not answer",
        ),
    ] {
        let refused = place.updates.index_add(&operator(), address).await;
        let refused = refused.unwrap_err();
        assert_eq!(refused.kind, kind, "{address}");
        assert!(refused.message.contains(says), "{}", refused.message);
    }
    assert_eq!(place.updates.overview().await.unwrap().indexes.len(), 1);

    // An address that is none may hold a password: it is not written down.
    let secret = "https://ana:hunter2@example.org/index.json";
    assert!(place.updates.index_add(&operator(), secret).await.is_err());
    let audit = place.store.recent(1000).await.unwrap();
    assert!(!format!("{audit:?}").contains("hunter2"));
}

#[tokio::test]
async fn a_viewer_is_refused_once_and_audited() {
    let place = Place::with(&[("notes app 1.0.0 0.10.0 -", &link("notes", "1.0.0"))]).await;
    let updates = &place.updates;
    let request = IndexInstall {
        index: "home".into(),
        key: "notes".into(),
        endpoint: None,
        service: None,
    };
    let add = updates.index_add(&viewer(), MOVED).await.map(|_| ());
    let remove = updates.index_remove(&viewer(), "home").await;
    let install = updates
        .install(&viewer(), &place.apps, request)
        .await
        .map(|_| ());
    for (action, result) in [
        (actions::INDEX_ADD, add),
        (actions::INDEX_REMOVE, remove),
        (actions::INSTALL, install),
    ] {
        assert_eq!(result.unwrap_err().kind, RefusalKind::Forbidden);
        let mut audited = place.audited(action).await;
        audited.retain(|(actor, _)| actor == "bia");
        assert_eq!(audited, [("bia".to_string(), "refused")], "{action}");
    }
    assert!(place.audited("app.install").await.is_empty());
    assert!(place.app("notes").await.is_none());
}

#[tokio::test]
async fn an_app_is_installed_granted_nothing_and_becomes_an_item() {
    let place = Place::with(&[("notes app 1.0.0 0.10.0 -", &link("notes", "1.0.0"))]).await;
    let app = place.install("notes", None).await.unwrap();
    assert_eq!(app.grants, Grants::default());
    let origin = app.origin.unwrap();
    let offered = place.updates.looks().offered("home", "notes").await;
    assert_eq!(
        (&*origin.index, &*origin.address, origin.digest),
        ("home", HOME, offered.unwrap().entry.digest())
    );
    // At once, without another look.
    assert_eq!(place.offered("app:apps/home/notes").await, None);
    let view = &place.updates.overview().await.unwrap().indexes[0].entries[0];
    assert_eq!(view.installed.as_deref(), Some("1.0.0"));
    for action in [actions::INSTALL, "app.install"] {
        let outcomes: Vec<_> = place.audited(action).await;
        let outcomes: Vec<_> = outcomes.iter().map(|(_, outcome)| *outcome).collect();
        assert_eq!(outcomes, ["requested", "succeeded"], "{action}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_install_answers_before_a_client_gives_up_on_a_long_scan() {
    let place = Place::beside(vec![("silent".into(), Arc::new(Silent))]);
    let listed = [("notes app 1.0.0 0.10.0 -", &*link("notes", "1.0.0"))];
    place.hosts.publish(HOME, "home", &listed);
    place.updates.index_add(&operator(), HOME).await.unwrap();
    // The command waits 10 seconds, and the secret is answered once.
    let install = place.install("notes", None);
    let installed = tokio::time::timeout(Duration::from_secs(10), install).await;
    installed.expect("the scan is not waited for").unwrap();
}

#[tokio::test]
async fn what_does_not_check_is_not_installed_and_says_why() {
    let notes = link("notes", "1.0.0");
    let place = Place::with(&[
        ("old app 1.0.0 0.9.0 0.10.0", &link("old", "1.0.0")),
        ("soon app 1.0.0 0.11.0 -", &link("soon", "1.0.0")),
        ("other app 1.0.0 0.10.0 -", &notes),
        ("notes app 1.1.0 0.10.0 -", &notes),
        ("tool program 1.0.0 0.10.0 -", "a tool"),
        ("broken app 1.0.0 0.10.0 -", "not a manifest"),
        ("personal-finance app 1.2.0 0.10.0 -", FINANCE),
    ])
    .await;
    for (key, endpoint, says) in [
        (
            "old",
            None,
            "held back: it works with paapeOS older than 0.10.0, and this one is 0.10.0",
        ),
        (
            "soon",
            None,
            "held back: it works with paapeOS 0.11.0 or newer",
        ),
        (
            "other",
            None,
            "lists other 1.0.0, and the manifest it gives is of notes 1.0.0",
        ),
        (
            "notes",
            None,
            "lists notes 1.1.0, and the manifest it gives is of notes 1.0.0",
        ),
        ("tool", None, "is a program"),
        ("broken", None, "the manifest of broken"),
        ("nothing", None, "has no \"nothing\""),
        ("personal-finance", None, "give the address it runs at"),
        (
            "personal-finance",
            Some("http://192.0.2.99"),
            "allowed_hosts",
        ),
    ] {
        let refused = place.install(key, endpoint).await.unwrap_err();
        assert!(refused.message.contains(says), "{key}: {}", refused.message);
    }
    assert!(place.apps.every().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_update_keeps_the_grants_still_asked_for_and_the_new_digest() {
    let key = "personal-finance app 1.2.0 0.10.0 -";
    let place = Place::with(&[(key, FINANCE)]).await;
    let first = place.install("personal-finance", Some(AT)).await.unwrap();
    // An operator grants afterwards.
    let manifest = Manifest::from_toml(FINANCE).unwrap();
    let grants = UpdateRequest {
        grants: Some(Grants::all(&manifest)),
        ..UpdateRequest::default()
    };
    place
        .apps
        .update(&operator(), "personal-finance", grants)
        .await
        .unwrap();

    // 1.3.0 no longer asks to read the machines.
    let next = FINANCE
        .replace("version = \"1.2.0\"", "version = \"1.3.0\"")
        .replace("reads = [\"machines\"]", "");
    let key = "personal-finance app 1.3.0 0.10.0 -";
    place.hosts.publish(HOME, "home", &[(key, &next)]);
    let run = place.update("app:apps/home/personal-finance").await;
    assert_eq!(run.state, RunState::Succeeded, "{run:?}");
    let app = place.app("personal-finance").await.unwrap();
    assert_eq!(app.manifest, Manifest::from_toml(&next).unwrap());
    assert!(app.grants.reads.is_empty());
    assert!(app.grants.may_run("mark_paid") && app.grants.notify);
    assert_eq!(app.endpoint.as_deref(), Some(AT));
    let (before, after) = (first.origin.unwrap(), app.origin.unwrap());
    let offered = place.updates.looks();
    let offered = offered.offered("home", "personal-finance").await.unwrap();
    assert_eq!(after.digest, offered.entry.digest());
    assert_ne!(before.digest, after.digest);
    assert_eq!(
        (before.index, before.address),
        (after.index, after.address.clone())
    );
    let updated = place.audited("app.update").await;
    assert_eq!(updated.last().unwrap(), &(ACTOR.to_string(), "succeeded"));

    // Nor is it put back: a person is told so, and it stays offered.
    let item: ItemRef = "app:apps/home/personal-finance".parse().unwrap();
    let refused = place.updates.restore_now(&operator(), &item).await;
    let refused = refused.unwrap_err();
    assert_eq!(refused.kind, RefusalKind::Conflict);
    assert!(refused.message.contains("not put back"), "{refused:?}");
    let status = place.updates.item(&item).await.unwrap();
    assert!(status.prefs.skipped.is_empty());
}

#[tokio::test]
async fn an_update_that_does_not_check_leaves_everything_as_it_was() {
    let item = "app:apps/home/notes";
    let place = Place::with(&[("notes app 1.0.0 0.10.0 -", &link("notes", "1.0.0"))]).await;
    place.install("notes", None).await.unwrap();
    let before = place.app("notes").await.unwrap();

    let next = link("notes", "1.1.0");
    let listed = [("notes app 1.1.0 0.10.0 -", next.as_str())];
    place.hosts.publish(HOME, "home", &listed);
    place.hosts.spoil();
    let run = place.update(item).await;
    assert_eq!(run.state, RunState::Failed, "{run:?}");
    let why = run.detail.unwrap();
    assert!(why.contains(&hex(next.as_bytes())), "{why}");
    assert_eq!(place.app("notes").await.unwrap(), before);

    // The right bytes under the entry of another version.
    let listed = [("notes app 1.2.0 0.10.0 -", next.as_str())];
    place.hosts.publish(HOME, "home", &listed);
    let run = place.update(item).await;
    assert_eq!(run.state, RunState::Failed, "{run:?}");
    assert_eq!(place.app("notes").await.unwrap(), before);

    // A target the index no longer offers, and one below what is there.
    let listed = [("notes app 1.3.0 0.10.0 -", next.as_str())];
    place.hosts.publish(HOME, "home", &listed);
    let updater = place.updates.updater_for(&item.parse().unwrap()).unwrap();
    for (version, says) in [("1.2.0", "look again"), ("0.9.0", "not put back")] {
        let target = format!("notes:{version}@sha256:{}", "ab".repeat(32));
        let refused = updater.apply(&item.parse().unwrap(), &target).await;
        let refused = refused.unwrap_err().to_string();
        assert!(refused.contains(says), "{refused}");
    }
    assert_eq!(place.app("notes").await.unwrap(), before);
}

#[tokio::test]
async fn an_app_installed_by_hand_is_never_taken_over() {
    let place = Place::with(&[("notes app 9.0.0 0.10.0 -", &link("notes", "9.0.0"))]).await;
    let by_hand = InstallRequest {
        manifest: Some(link("notes", "1.0.0")),
        ..InstallRequest::default()
    };
    place.apps.install(&operator(), by_hand).await.unwrap();
    let before = place.app("notes").await.unwrap();
    assert!(before.origin.is_none());
    place.updates.scan_now(&operator()).await.unwrap();
    assert_eq!(place.offered("app:apps/hand/notes").await, None);

    let refused = place.install("notes", None).await.unwrap_err();
    assert_eq!(refused.kind, RefusalKind::Conflict);
    let item: ItemRef = "app:apps/hand/notes".parse().unwrap();
    let offered = place.updates.looks().offered("home", "notes").await;
    let target = offered.unwrap().entry.exact();
    let updater = place.updates.updater_for(&item).unwrap();
    let refused = updater.apply(&item, &target).await.unwrap_err();
    assert!(refused.to_string().contains("by hand"), "{refused}");
    assert_eq!(place.app("notes").await.unwrap(), before);
}

#[tokio::test]
async fn what_came_from_a_removed_index_stays_and_is_offered_nothing() {
    let item = "app:apps/home/notes";
    let place = Place::with(&[("notes app 1.0.0 0.10.0 -", &link("notes", "1.0.0"))]).await;
    place.install("notes", None).await.unwrap();
    let listed = [("notes app 1.1.0 0.10.0 -", &*link("notes", "1.1.0"))];
    place.hosts.publish(HOME, "home", &listed);
    place.updates.scan_now(&operator()).await.unwrap();
    assert_eq!(place.offered(item).await.as_deref(), Some("1.1.0"));

    let missing = place.updates.index_remove(&operator(), "other").await;
    assert_eq!(missing.unwrap_err().kind, RefusalKind::NotFound);
    place
        .updates
        .index_remove(&operator(), "home")
        .await
        .unwrap();
    assert!(place.updates.overview().await.unwrap().indexes.is_empty());
    assert!(place.app("notes").await.is_some());
    assert_eq!(place.offered(item).await, None);
    // The same index again offers it at once; at another address it does not.
    place.hosts.publish(MOVED, "home", &listed);
    place.updates.index_add(&operator(), MOVED).await.unwrap();
    assert_eq!(place.offered(item).await, None);
    place
        .updates
        .index_remove(&operator(), "home")
        .await
        .unwrap();
    place.updates.index_add(&operator(), HOME).await.unwrap();
    assert_eq!(place.offered(item).await.as_deref(), Some("1.1.0"));
}

#[tokio::test]
async fn an_index_of_the_configuration_is_not_removed_here() {
    let place = Place::new();
    let mut settings = settings(true);
    settings.indexes = vec![paapeos_core::updates::settings::IndexEntry {
        id: "home".into(),
        address: HOME.into(),
    }];
    let updates = Arc::new(Updates::new(
        settings,
        Adapters {
            indexes: Some(place.hosts.clone()),
            ..Adapters::default()
        },
        place.store.clone(),
        place.store.clone(),
        Arc::new(ManualClock::new(NOON)),
    ));
    let refused = updates.index_remove(&operator(), "home").await.unwrap_err();
    assert_eq!(refused.kind, RefusalKind::Conflict);
    assert!(refused.message.contains("configuration"), "{refused:?}");
}

#[tokio::test]
async fn the_screen_says_an_index_is_not_signed_and_offers_what_can_be_installed() {
    let place = Place::with(&[
        ("notes app 1.0.0 0.10.0 -", &link("notes", "1.0.0")),
        ("soon app 1.0.0 0.11.0 -", &link("soon", "1.0.0")),
        ("tool program 1.0.0 0.10.0 -", "a tool"),
    ])
    .await;
    let i18n = I18n::load().unwrap();
    let drawn = |caller: Principal, lang, overview| {
        let tx = Texts {
            i18n: &i18n,
            lang,
            site: "",
            adapters: &[],
            caller: Some(&caller),
            asker: &paapeos_core::people::NOBODY,
        };
        serde_json::to_string(&screen(&tx, &Ok(overview))).unwrap()
    };
    // Before the first scan, and after it.
    for scanned in [false, true] {
        if scanned {
            place.updates.scan().await.unwrap();
        }
        let overview = place.updates.overview().await.unwrap();
        for (lang, says) in [
            (Lang::En, "Not signed"),
            (Lang::Es, "Sin firma"),
            (Lang::Pt, "Sem assinatura"),
        ] {
            let seen = drawn(viewer(), lang, overview.clone());
            assert!(seen.contains(says), "{seen}");
            assert!(!seen.contains("updates_in"), "a viewer acts on nothing");
        }
        let seen = drawn(operator(), Lang::En, overview);
        assert!(seen.contains("Held back until paapeOS is 0.11.0 or newer"));
        assert!(seen.contains("updates_index_add") && seen.contains("updates_index_remove"));
        assert_eq!(seen.matches("\"updates_install\"").count(), 1, "{seen}");
        assert!(seen.contains("This index is not signed"));
    }
}
