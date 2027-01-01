//! Apps and programs (ADR 59): what an index offers them, what this
//! server's version holds back, when an index is looked at, who is told,
//! and their updates through the journal.

use super::*;
use crate::apps::{Apps, AppsSettings};
use crate::screens::{updates::updates as screen, Texts};
use paapeos_core::apps::{AppRecord, AppState, Grants, InstalledApp, Manifest, Origin};
use paapeos_core::comms::{ChannelEntry, CommsSettings, MessageKind, OutboxQuery, Route};
use paapeos_core::ports::{AppStore, OutboxStore};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::updates::index::{read_exact, Fit, Index};
use paapeos_core::updates::settings::{IndexEntry, Rule};
use paapeos_core::updates::{FileAt, IndexFailure, IndexPlace, ReadIndex, Trust};
use std::path::Path;

const HOME: &str = "https://example.org/index.json";
const HOUR: u64 = 3600;

/// `key kind version min before`, `-` for no `before`.
fn index(id: &str, entries: &[&str]) -> Index {
    let entries: Vec<serde_json::Value> = entries
        .iter()
        .map(|entry| {
            let part: Vec<&str> = entry.split(' ').collect();
            // Other files for each version, as a publisher has.
            let seed: usize = part[2].bytes().map(usize::from).sum();
            let mut server = serde_json::json!({"min": part[3]});
            if part[4] != "-" {
                server["before"] = part[4].into();
            }
            serde_json::json!({
                "key": part[0], "kind": part[1], "name": part[0], "version": part[2],
                "server": server,
                "files": [{"platform": "any", "url": "https://example.org/file",
                           "size": seed, "sha256": "ab".repeat(32)}],
            })
        })
        .collect();
    let text = serde_json::json!({"format": 1, "id": id, "name": "Home", "entries": entries});
    Index::from_json(text.to_string().as_bytes()).unwrap()
}

/// Indexes as their hosts answer, by address (`project` for the project's).
#[derive(Default)]
struct Hosts {
    answers: Mutex<BTreeMap<String, Result<Index, IndexFailure>>>,
    asked: Mutex<Vec<String>>,
}

impl Hosts {
    fn serve(&self, at: &str, entries: &[&str]) {
        let id = if at == "project" { "paapeos" } else { "home" };
        self.answer(at, Ok(index(id, entries)));
    }

    fn answer(&self, at: &str, answer: Result<Index, IndexFailure>) {
        self.answers.lock().unwrap().insert(at.into(), answer);
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

#[async_trait]
impl Indexes for Hosts {
    async fn read(&self, place: &IndexPlace) -> Result<ReadIndex, IndexFailure> {
        let (at, address, trust) = match place {
            IndexPlace::Project | IndexPlace::Release { .. } => (
                "project",
                "https://example.org/latest/index.json",
                Trust::Signed {
                    signer: "the project".into(),
                    release: "v0.14.0".into(),
                },
            ),
            IndexPlace::Other { address } => (address.as_str(), address.as_str(), Trust::Unsigned),
        };
        self.asked.lock().unwrap().push(at.to_string());
        let answers = self.answers.lock().unwrap();
        let index = answers.get(at).cloned().unwrap_or_else(|| {
            Err(IndexFailure::Unreachable(format!(
                "{address} does not answer"
            )))
        })?;
        Ok(ReadIndex {
            index,
            address: address.into(),
            trust,
        })
    }

    async fn bytes(&self, _: &FileAt) -> Result<Vec<u8>, IndexFailure> {
        unreachable!("the engine reads no file")
    }

    async fn save(&self, _: &FileAt, _: &Path) -> Result<(), IndexFailure> {
        unreachable!("the engine reads no file")
    }
}

/// What is installed from indexes, and what updates it.
#[derive(Default)]
struct Shelf {
    items: Mutex<Vec<InstalledItem>>,
    applied: Mutex<Vec<String>>,
    hang_after_apply: AtomicBool,
    reached: AtomicBool,
    health_reads: AtomicUsize,
    /// Why every change is refused, when it is.
    refuses: Mutex<Option<String>>,
}

fn exact(key: &str, version: &str) -> String {
    format!("{key}:{version}@sha256:{}", "cd".repeat(32))
}

impl Shelf {
    fn put(&self, item: &str, installed: Installed) {
        let item: ItemRef = item.parse().unwrap();
        let mut items = self.items.lock().unwrap();
        items.retain(|known| known.item != item);
        items.push(InstalledItem {
            item,
            installed,
            traits: Traits::default(),
            health: None,
            product: None,
        });
    }

    fn app(&self, version: &str, address: Option<&str>) {
        let from = if address.is_some() { "home" } else { "hand" };
        self.put(
            &format!("app:apps/{from}/notes"),
            Installed::App {
                version: version.into(),
                exact: exact("notes", version),
                index: address.map(|_| from.into()),
                address: address.map(str::to_string),
            },
        );
    }

    fn program(&self, version: &str) {
        self.program_of(version, HOME);
    }

    fn program_of(&self, version: &str, address: &str) {
        self.put(
            "program:programs/home/player",
            Installed::Program {
                version: version.into(),
                exact: exact("player", version),
                index: "home".into(),
                address: address.into(),
            },
        );
    }
}

#[async_trait]
impl Inventory for Shelf {
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>> {
        Ok(self.items.lock().unwrap().clone())
    }
}

#[async_trait]
impl Updater for Shelf {
    fn handles(&self, item: &ItemRef) -> bool {
        item.kind.is_indexed()
    }

    async fn current(&self, item: &ItemRef) -> ProviderResult<String> {
        let items = self.items.lock().unwrap();
        let found = items.iter().find(|known| known.item == *item);
        match found.map(|known| &known.installed) {
            Some(Installed::App { exact, .. } | Installed::Program { exact, .. }) => {
                Ok(exact.clone())
            }
            _ => Err(ProviderError::Unreachable("not there".into())),
        }
    }

    async fn apply(&self, item: &ItemRef, target: &str) -> ProviderResult<()> {
        if let Some(why) = self.refuses.lock().unwrap().clone() {
            return Err(ProviderError::Unreachable(why));
        }
        let (_, to, _) = read_exact(target).expect("a target is an exact entry");
        for known in self.items.lock().unwrap().iter_mut() {
            if known.item != *item {
                continue;
            }
            if let Installed::App { version, exact, .. }
            | Installed::Program { version, exact, .. } = &mut known.installed
            {
                *version = to.to_string();
                *exact = target.to_string();
            }
        }
        self.applied.lock().unwrap().push(target.to_string());
        if self.hang_after_apply.load(Ordering::SeqCst) {
            self.reached.store(true, Ordering::SeqCst);
            std::future::pending::<()>().await;
        }
        Ok(())
    }

    async fn health(&self, _: &ItemRef) -> ProviderResult<ItemHealth> {
        self.health_reads.fetch_add(1, Ordering::SeqCst);
        Ok(healthy())
    }

    fn settles(&self) -> bool {
        false
    }
}

struct House {
    hosts: Arc<Hosts>,
    shelf: Arc<Shelf>,
    store: Arc<MemoryStore>,
    clock: Arc<ManualClock>,
    settings: UpdatesSettings,
}

impl House {
    /// Reads the index `home`, and has an app and a program of it.
    fn new() -> House {
        let mut settings = settings(true);
        settings.sources.registries = false;
        settings.notify = vec!["ana".into()];
        settings.indexes = vec![IndexEntry {
            id: "home".into(),
            address: HOME.into(),
        }];
        let house = House {
            hosts: Arc::default(),
            shelf: Arc::default(),
            store: Arc::default(),
            clock: Arc::new(ManualClock::new(NOON)),
            settings,
        };
        house.shelf.app("1.0.0", Some(HOME));
        house.shelf.program("2.0.0");
        house
    }

    fn serves(self, entries: &[&str]) -> House {
        self.hosts.serve(HOME, entries);
        self
    }

    /// The server of version `version`, started over what the house keeps.
    fn at(&self, version: &str) -> Arc<Updates> {
        let comms = CommsSettings {
            enabled: true,
            channels: [(
                "centre".to_string(),
                ChannelEntry {
                    adapter: "centre".into(),
                    options: toml::Table::new(),
                },
            )]
            .into(),
            routes: vec![Route {
                kinds: vec![],
                min_priority: paapeos_core::comms::Priority::Low,
                channels: vec!["centre".into()],
                digest: false,
            }],
            ..CommsSettings::default()
        };
        let centre: Arc<dyn paapeos_core::ports::Channel> =
            Arc::new(crate::comms::CentreChannel::new(self.store.clone(), 50));
        let comms = Comms::new(
            self.store.clone(),
            self.store.clone(),
            self.clock.clone(),
            comms,
            [("centre".to_string(), centre)].into(),
        )
        .unwrap();
        let adapters = Adapters {
            inventories: vec![
                ("shelf".into(), self.shelf.clone() as Arc<dyn Inventory>),
                ("paapeos".into(), Arc::new(ServerInventory::new(version))),
            ],
            indexes: Some(self.hosts.clone()),
            updaters: vec![self.shelf.clone()],
            ..Adapters::default()
        };
        Arc::new(
            Updates::new(
                self.settings.clone(),
                adapters,
                self.store.clone(),
                self.store.clone(),
                self.clock.clone(),
            )
            .with_version(version)
            .with_comms(Arc::new(comms))
            .with_poll(Duration::from_millis(5))
            // Longer than any test: only what does not settle ends.
            .with_settle(Duration::from_secs(3600)),
        )
    }

    /// What was sent, oldest first: the subject and the text.
    async fn told(&self) -> Vec<(String, String)> {
        self.sent(MessageKind::Notice).await
    }

    async fn sent(&self, kind: MessageKind) -> Vec<(String, String)> {
        let query = OutboxQuery {
            state: None,
            before: None,
            limit: 100,
        };
        let mut told = Vec::new();
        for delivery in self.store.deliveries(query).await.unwrap() {
            let stored = self.store.message(delivery.message).await.unwrap().unwrap();
            if stored.message.kind == kind {
                told.push((stored.message.subject, stored.message.text));
            }
        }
        told.reverse();
        told
    }
}

fn of<'a>(scan: &'a Scan, item: &str) -> &'a ItemStatus {
    scan.items
        .iter()
        .find(|status| status.installed.item.to_string() == item)
        .unwrap_or_else(|| panic!("no {item} in the scan"))
}

const APP: &str = "app:apps/home/notes";
const PROGRAM: &str = "program:programs/home/player";

fn source<'a>(scan: &'a Scan, name: &str) -> &'a paapeos_core::updates::view::SourceOutcome {
    scan.sources.iter().find(|s| s.name == name).unwrap()
}

#[tokio::test]
async fn an_app_and_a_program_are_offered_their_own_versions_and_wait_for_a_person() {
    let house = House::new().serves(&["notes app 1.2.0 0.13.0 -", "player program 3.0.0 0.13.0 -"]);
    let updates = house.at("0.13.0");
    let scan = updates.scan().await.unwrap();
    assert!(source(&scan, "index:home").ok);

    let app = of(&scan, APP);
    let candidate = app.candidate.as_ref().unwrap();
    assert_eq!(
        (candidate.version.as_str(), candidate.class),
        ("1.2.0", ChangeClass::Minor)
    );
    let offered = updates.looks().offered("home", "notes").await.unwrap();
    assert_eq!(candidate.target, offered.entry.exact());
    assert_eq!(
        (offered.address.as_str(), offered.trust, offered.fit),
        (HOME, Trust::Unsigned, Fit::Fits)
    );
    assert_eq!(
        (app.decision.when, app.decision.why, app.appliable),
        (When::Manual, Why::AutoOff, true)
    );
    assert!(matches!(
        app.coverage,
        paapeos_core::updates::Coverage::Unsupported { .. }
    ));

    let program = of(&scan, PROGRAM);
    let candidate = program.candidate.as_ref().unwrap();
    assert_eq!(
        (candidate.version.as_str(), candidate.class),
        ("3.0.0", ChangeClass::Major)
    );
    assert_eq!(program.decision.when, When::Manual);

    let view = &updates.overview().await.unwrap().indexes[0];
    assert_eq!(
        (view.id.as_str(), view.address.as_str(), view.looked_at),
        ("home", HOME, Some(NOON))
    );
    let notes = &view.entries[0];
    assert_eq!(notes.item.as_ref().unwrap().to_string(), APP);
    assert_eq!(notes.installed.as_deref(), Some("1.0.0"));

    for missing in [("home", "other"), ("elsewhere", "notes")] {
        let refused = updates.looks().offered(missing.0, missing.1).await;
        assert_eq!(refused.unwrap_err().kind, RefusalKind::NotFound);
    }
}

#[tokio::test]
async fn a_rule_makes_one_automatic_and_track_none_offers_nothing() {
    let mut house =
        House::new().serves(&["notes app 1.2.0 0.13.0 -", "player program 2.1.0 0.13.0 -"]);
    house.settings.rules = vec![
        Rule {
            pattern: "app:*".into(),
            auto: Some(true),
            ..Rule::default()
        },
        Rule {
            pattern: "program:*".into(),
            track: Some(paapeos_core::updates::version::Track::None),
            ..Rule::default()
        },
    ];
    let scan = house.at("0.13.0").scan().await.unwrap();
    assert_eq!(of(&scan, APP).decision.when, When::Window);
    let program = of(&scan, PROGRAM);
    assert!(program.candidate.is_none() && program.newer_error.is_none());
}

#[tokio::test]
async fn only_the_index_it_came_from_offers_it_a_version() {
    let house = House::new().serves(&["notes app 9.0.0 0.13.0 -", "player app 9.0.0 0.13.0 -"]);
    house.shelf.items.lock().unwrap().clear();
    house.shelf.app("1.0.0", None);
    house
        .shelf
        .app("1.0.0", Some("https://old.example.org/index.json"));
    house.shelf.program("2.0.0");
    let updates = house.at("0.13.0");
    let scan = updates.scan().await.unwrap();
    let by_hand = of(&scan, "app:apps/hand/notes");
    assert!(by_hand.candidate.is_none());
    assert_eq!(by_hand.decision.when, When::UpToDate);
    let moved = of(&scan, APP);
    assert!(moved.candidate.is_none());
    assert_eq!(
        moved.newer_error.as_deref(),
        Some("its index is now at another address")
    );
    // An entry with its key and another kind is not it.
    assert!(of(&scan, PROGRAM).candidate.is_none());
    let views = updates.overview().await.unwrap().indexes;
    assert!(views[0].entries.iter().all(|entry| entry.item.is_none()));
    assert!(house.told().await.is_empty());
}

#[tokio::test]
async fn a_server_outside_the_range_holds_it_back_and_nothing_changes() {
    let house = House::new().serves(&[
        "notes app 1.2.0 0.14.0 -",
        "player program 2.1.0 0.12.0 0.13.0",
    ]);
    let updates = house.at("0.13.0");
    let scan = updates.scan().await.unwrap();
    for (item, fit, why) in [
        (APP, Fit::ServerTooOld, Why::ServerTooOld),
        (PROGRAM, Fit::ServerTooNew, Why::ServerTooNew),
    ] {
        let status = of(&scan, item);
        assert!(status.candidate.is_some(), "{item} is shown");
        assert_eq!(status.fit, fit);
        assert_eq!(
            (status.decision.when, status.decision.why),
            (When::Held, why)
        );
        // Not even for a person, nor when they say it is automatic.
        let id: ItemRef = item.parse().unwrap();
        updates.auto(&operator(), &id, Some(true)).await.unwrap();
        assert_eq!(updates.item(&id).await.unwrap().decision.why, why);
        let refused = updates.apply_now(&operator(), &id).await.unwrap_err();
        assert_eq!(refused.kind, RefusalKind::Conflict);
    }
    assert!(house.shelf.applied.lock().unwrap().is_empty());
    assert!(updates.runs(None, 10).await.unwrap().is_empty());
    let told = house.told().await;
    assert!(told[0].1.contains("held back") && told[0].1.contains("0.14.0 or newer"));
    assert!(told[1].1.contains("older than 0.13.0"), "{told:?}");

    // The server is updated: the same entry can now be installed.
    let scan = house.at("0.14.0").scan().await.unwrap();
    assert_eq!(of(&scan, APP).fit, Fit::Fits);
    assert_eq!(of(&scan, APP).decision.when, When::Window);
}

#[tokio::test]
async fn the_screen_counts_and_lists_apart_what_is_held_back() {
    let house = House::new().serves(&["notes app 1.2.0 0.14.0 -", "player program 2.1.0 0.13.0 -"]);
    let updates = house.at("0.13.0");
    updates.scan().await.unwrap();
    let overview = updates.overview().await;
    let i18n = I18n::load().unwrap();
    for (lang, held, bound) in [
        (Lang::En, "1 newer version held back", "0.14.0 or newer"),
        (Lang::Es, "1 versión nueva en espera", "0.14.0 o posterior"),
        (Lang::Pt, "1 versão nova em espera", "0.14.0 ou mais novo"),
    ] {
        let tx = Texts {
            i18n: &i18n,
            lang,
            site: "Home lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let blocks = serde_json::to_value(screen(&tx, &overview)).unwrap()["blocks"].clone();
        // The figure, and its answer.
        assert_eq!(blocks[0]["figure"]["behind"], 1);
        let detail = blocks[1]["eyebrow"].as_str().unwrap();
        assert!(detail.contains(held), "{detail}");
        let number = &blocks[1]["facts"][0]["value"];
        assert_eq!(number, "1", "one needs a person");
        // The first list is what can be updated, the second what cannot.
        let (free, waiting) = (blocks[2].to_string(), blocks[3].to_string());
        assert!(free.contains("player") && !free.contains("notes"), "{free}");
        assert!(waiting.contains("notes") && waiting.contains(bound));
        assert!(!waiting.contains("{version}") && !waiting.contains("player"));
    }
}

#[tokio::test]
async fn an_index_is_looked_at_every_twelve_hours_or_when_a_person_asks() {
    let house = House::new();
    let updates = house.at("0.13.0");
    // It fails: that is a look too.
    let scan = updates.scan().await.unwrap();
    assert!(!source(&scan, "index:home").ok);
    assert!(of(&scan, APP).newer_error.is_some());
    house.hosts.serve(HOME, &["notes app 1.2.0 0.13.0 -"]);
    house.clock.set(NOON + 12 * HOUR - 1);
    // Nor does a restart look sooner.
    house.at("0.13.0").scan().await.unwrap();
    assert_eq!(house.hosts.asked(), 1);
    house.clock.set(NOON + 12 * HOUR);
    let scan = updates.scan().await.unwrap();
    assert_eq!(house.hosts.asked(), 2);
    assert!(of(&scan, APP).candidate.is_some());
    updates.scan().await.unwrap();
    assert_eq!(house.hosts.asked(), 2);
    updates.scan_now(&operator()).await.unwrap();
    assert_eq!(house.hosts.asked(), 3);
}

#[tokio::test]
async fn a_read_that_lowers_a_version_or_fails_keeps_the_last_good_one() {
    let house = House::new().serves(&["notes app 1.2.0 0.13.0 -"]);
    let updates = house.at("0.13.0");
    updates.scan().await.unwrap();
    house.hosts.serve(HOME, &["notes app 1.1.0 0.13.0 -"]);
    let kept = |scan: &Scan, reason: &str| {
        let source = source(scan, "index:home");
        let detail = source.detail.clone().unwrap_or_default();
        assert!(!source.ok && detail.contains(reason), "{source:?}");
        let candidate = of(scan, APP).candidate.as_ref().unwrap();
        assert_eq!(candidate.version, "1.2.0");
    };
    kept(&updates.scan_now(&operator()).await.unwrap(), "notes");
    // An index that says it is another one.
    let other = index("other", &["notes app 5.0.0 0.13.0 -"]);
    house.hosts.answer(HOME, Ok(other));
    kept(&updates.scan_now(&operator()).await.unwrap(), "other");
    let down = IndexFailure::Unreachable("https://git.example.org is down".into());
    house.hosts.answer(HOME, Err(down));
    kept(&updates.scan_now(&operator()).await.unwrap(), "is down");
    let looked = updates.looks().looked("home").await.unwrap().unwrap();
    assert!(looked.read.is_some() && looked.error.is_some());

    // Why is for operators.
    let service = crate::Service::new(
        crate::Providers::default(),
        Vec::new(),
        Duration::from_secs(1),
    )
    .with_updates(updates.clone());
    let viewer = Principal {
        name: "bia".into(),
        role: Role::Viewer,
    };
    for (caller, told) in [
        (None, false),
        (Some(viewer), false),
        (Some(operator()), true),
    ] {
        let overview = service.updates_overview(caller.as_ref()).await.unwrap();
        assert!(overview.indexes[0].error.is_some());
        let text = serde_json::to_string(&overview).unwrap();
        assert_eq!(text.contains("git.example.org"), told, "{caller:?}");
    }
}

#[tokio::test]
async fn where_an_index_is_read_from_is_for_operators_and_its_query_for_nobody() {
    let at = "https://index.lan.example.org/index.json?token=k3y";
    let mut house = House::new();
    house.settings.sources.index = true;
    house.settings.indexes[0].address = at.into();
    house.shelf.app("1.0.0", Some(at));
    house.shelf.program_of("2.0.0", at);
    let mut listed = index(
        "home",
        &["notes app 1.2.0 0.13.0 -", "player program 2.1.0 0.13.0 -"],
    );
    for entry in &mut listed.entries {
        entry.files[0].url = "https://index.lan.example.org/file?token=k3y".into();
        entry.page = Some("https://index.lan.example.org/notes".into());
    }
    house.hosts.answer(at, Ok(listed));
    let project = &["server program 0.14.0 0.14.0 -"];
    house.hosts.serve("project", project);
    let updates = house.at("0.13.0");
    let service = crate::Service::new(
        crate::Providers::default(),
        Vec::new(),
        Duration::from_secs(1),
    )
    .with_updates(updates.clone())
    .with_apps(installed_apps("viewer").await);
    updates.scan().await.unwrap();
    let viewer = Principal {
        name: "bia".into(),
        role: Role::Viewer,
    };
    let i18n = I18n::load().unwrap();
    for (caller, told) in [
        (None, false),
        (Some(viewer), false),
        (Some(operator()), true),
    ] {
        let overview = service.updates_overview(caller.as_ref()).await.unwrap();
        let home = overview.indexes.iter().find(|i| i.id == "home").unwrap();
        // The whole address was compared: both are items of the index.
        let of_it = |scan: &Scan, item| of(scan, item).candidate.is_some();
        let scan = overview.scan.as_ref().unwrap();
        assert!(of_it(scan, APP) && of_it(scan, "program:programs/home/player"));
        assert_eq!(home.entries.len(), 2);
        let project = overview.indexes.iter().find(|i| i.id == "paapeos").unwrap();
        assert_eq!(project.address, "https://example.org/latest/index.json");
        assert_eq!(
            project.entries[0].entry.files[0].url,
            "https://example.org/file"
        );
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "Home lab",
            adapters: &[],
            caller: caller.as_ref(),
            asker: &paapeos_core::people::NOBODY,
        };
        let shown = service.updates_screen(&tx).await;
        for text in [
            serde_json::to_string(&overview).unwrap(),
            serde_json::to_string(&shown).unwrap(),
        ] {
            assert_eq!(text.contains("index.lan"), told, "{caller:?}: {text}");
            assert!(!text.contains("k3y"), "{caller:?}: {text}");
        }
    }
    // Neither does the audit log keep a query.
    let other = "https://other.example.org/index.json?token=k3y";
    let down = IndexFailure::Unreachable("it is down".into());
    house.hosts.answer(other, Err(down));
    assert!(updates.index_add(&operator(), other).await.is_err());
    let audit = format!("{:?}", house.store.recent(1000).await.unwrap());
    assert!(audit.contains("other.example.org") && !audit.contains("k3y"));
}

#[tokio::test]
async fn why_a_file_of_an_index_could_not_be_read_names_its_address_to_operators_only() {
    let house = House::new().serves(&["player program 2.1.0 0.13.0 -"]);
    // As the reader of indexes says it.
    let why = "https://index.lan.example.org/player.apk: timed out";
    *house.shelf.refuses.lock().unwrap() = Some(why.into());
    let updates = house.at("0.13.0");
    let service = crate::Service::new(
        crate::Providers::default(),
        Vec::new(),
        Duration::from_secs(1),
    )
    .with_updates(updates.clone());
    updates.scan().await.unwrap();
    let id: ItemRef = PROGRAM.parse().unwrap();
    updates.apply_now(&operator(), &id).await.unwrap();
    let mut run = until_ended(&updates).await;
    assert_eq!(run.state, RunState::Failed);
    // One that is being put back, and one whose putting back failed too.
    run.state = RunState::Restoring;
    *updates.running.lock().unwrap() = Some(run);
    let stopped = format!("run-0000000001 broken on {PROGRAM}: putting it back failed: {why}");
    updates
        .change_meta(|meta| meta.stopped = Some(stopped))
        .await
        .unwrap();
    let viewer = Principal {
        name: "bia".into(),
        role: Role::Viewer,
    };
    for (caller, told) in [
        (None, false),
        (Some(viewer), false),
        (Some(operator()), true),
    ] {
        let overview = service.updates_overview(caller.as_ref()).await.unwrap();
        let runs = service.updates_runs(caller.as_ref(), None, 10).await;
        let running = overview.running.unwrap().detail.unwrap();
        let last = runs.unwrap()[0].detail.clone().unwrap();
        for text in [overview.stopped.unwrap(), running, last] {
            assert_eq!(text.contains("index.lan"), told, "{caller:?}: {text}");
            assert!(text.ends_with(": timed out"), "{caller:?}: {text}");
        }
    }
}

#[tokio::test]
async fn an_index_no_longer_named_or_moved_is_forgotten() {
    let mut house = House::new().serves(&["notes app 1.2.0 0.13.0 -"]);
    house.at("0.13.0").scan().await.unwrap();
    // At another address it is read at once, whatever the old one said.
    let moved = "https://moved.example.org/index.json";
    house.settings.indexes[0].address = moved.into();
    house.hosts.serve(moved, &["notes app 1.1.0 0.13.0 -"]);
    let updates = house.at("0.13.0");
    let scan = updates.scan().await.unwrap();
    assert!(source(&scan, "index:home").ok);
    assert!(of(&scan, APP).candidate.is_none());
    house.settings.indexes.clear();
    let updates = house.at("0.13.0");
    updates.scan().await.unwrap();
    assert!(updates.looks().looked("home").await.unwrap().is_none());
    assert!(updates.overview().await.unwrap().indexes.is_empty());
}

#[tokio::test]
async fn the_projects_index_tells_the_servers_own_version() {
    let mut house = House::new();
    house.settings.sources.index = true;
    house
        .hosts
        .serve("project", &["server program 0.14.0 0.14.0 -"]);
    let updates = house.at("0.13.0");
    let scan = updates.scan().await.unwrap();
    let server = of(&scan, "paapeos:paapeos/server/paaped");
    let candidate = server.candidate.as_ref().unwrap();
    assert_eq!(candidate.version, "0.14.0");
    assert_eq!(
        (server.fit, server.appliable, server.decision.why),
        (Fit::Fits, false, Why::NoUpdater)
    );
    let project = &updates.overview().await.unwrap().indexes[0];
    assert!(matches!(project.trust, Some(Trust::Signed { .. })));
    assert_eq!(project.entries[0].installed.as_deref(), Some("0.13.0"));
    // The server was updated: the last scan shows the version it runs now.
    let next = house.at("0.14.0");
    let project = &next.overview().await.unwrap().indexes[0];
    assert_eq!(project.entries[0].installed.as_deref(), Some("0.14.0"));
    let item: ItemRef = "paapeos:paapeos/server/paaped".parse().unwrap();
    assert_eq!(
        next.item(&item).await.unwrap().installed.installed,
        Installed::Paapeos {
            version: "0.14.0".into()
        }
    );
    // Only apps and programs are announced.
    assert!(house.told().await.is_empty());
}

#[tokio::test]
async fn a_version_is_told_once_unless_it_is_skipped() {
    let house = House::new().serves(&["notes app 1.1.0 0.13.0 -", "player program 2.1.0 0.13.0 -"]);
    let updates = house.at("0.13.0");
    updates.scan().await.unwrap();
    updates.scan().await.unwrap();
    let told = house.told().await;
    assert_eq!(told.len(), 2, "one for each: {told:?}");
    assert_eq!(told[0].0, "New version of notes: 1.1.0");
    for part in [APP, "from 1.0.0 to 1.1.0", "the index home"] {
        assert!(told[0].1.contains(part), "{part}: {}", told[0].1);
    }
    let restarted = house.at("0.13.0");
    restarted.scan().await.unwrap();
    assert_eq!(house.told().await.len(), 2, "a restart says nothing again");

    house.hosts.serve(
        HOME,
        &["notes app 1.2.0 0.13.0 -", "player program 2.1.0 0.13.0 -"],
    );
    restarted.scan_now(&operator()).await.unwrap();
    let told = house.told().await;
    assert_eq!(told.len(), 3);
    assert_eq!(told[2].0, "New version of notes: 1.2.0");

    // Skipped before it was ever told.
    house.store.delete("updates.meta").await.unwrap();
    let app: ItemRef = APP.parse().unwrap();
    restarted.skip(&operator(), &app).await.unwrap();
    restarted.scan().await.unwrap();
    let told = house.told().await;
    assert!(told[3..]
        .iter()
        .all(|(subject, _)| !subject.contains("notes")));
}

#[tokio::test]
async fn an_exploited_vulnerability_reaches_people_once() {
    let house = House::new().serves(&[]);
    let updates = house.at("0.13.0");
    let mut scan = updates.scan().await.unwrap();
    scan.items[0]
        .advisories
        .push(paapeos_core::updates::Advisory {
            id: "CVE-2026-0001".into(),
            aliases: vec![],
            summary: String::new(),
            severity: paapeos_core::updates::Severity::High,
            package: "openssl".into(),
            fixed: vec![],
            url: None,
            exploited: Some(true),
            epss: None,
        });
    updates.alert_exploited(&scan).await;
    updates.alert_exploited(&scan).await;
    let sent = house.sent(MessageKind::Alert).await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].1.contains("CVE-2026-0001"));
}

#[tokio::test]
async fn messages_speak_the_language_of_the_server() {
    use paapeos_core::presentation::i18n::Lang;
    let house = House::new().serves(&["notes app 1.1.0 0.14.0 -", "player program 2.1.0 0.13.0 -"]);
    let updates = house.at("0.13.0");
    updates.comms.as_ref().unwrap().set_language(Lang::Pt);
    let mut scan = updates.scan().await.unwrap();
    let new = house.told().await;
    assert_eq!(new[0].0, "Nova versão de notes: 1.1.0");
    assert!(
        new[0].1.starts_with("O aplicativo notes")
            && new[0].1.contains("de 1.0.0 para 1.1.0, do índice home")
            && new[0]
                .1
                .contains("paapeOS 0.13.0, e ela precisa do 0.14.0 ou mais novo"),
        "{new:?}"
    );
    assert!(
        new[1].1.starts_with("O programa player") && new[1].1.contains("Abra Atualizações"),
        "{new:?}"
    );

    scan.items[0]
        .advisories
        .push(paapeos_core::updates::Advisory {
            id: "CVE-2026-0001".into(),
            aliases: vec![],
            summary: String::new(),
            severity: paapeos_core::updates::Severity::High,
            package: "openssl".into(),
            fixed: vec![],
            url: None,
            exploited: Some(true),
            epss: None,
        });
    updates.alert_exploited(&scan).await;
    let status = of(&scan, PROGRAM);
    let mut run = updates
        .apply_now(&operator(), &status.installed.item)
        .await
        .unwrap();
    until_ended(&updates).await;
    for (id, state) in [
        ("a", RunState::Broken),
        ("b", RunState::Failed),
        ("c", RunState::Restored),
    ] {
        run.id = id.into();
        run.state = state;
        updates.alert_failed(&run).await;
    }
    let alerts = house.sent(MessageKind::Alert).await;
    let subjects: Vec<&str> = alerts.iter().map(|(subject, _)| subject.as_str()).collect();
    assert!(
        subjects[0].starts_with("Vulnerabilidade explorada em "),
        "{subjects:?}"
    );
    assert_eq!(
        subjects[1..],
        [
            "A atualização de player requer ação",
            "A atualização de player falhou",
            "A atualização de player foi desfeita"
        ]
    );
    assert!(alerts[0].1.contains("Ela não será corrigida sozinha."));
    assert!(alerts[1].1.contains("até um administrador retomar"));

    updates.summarise(NOON).await;
    updates.summarise(NOON + 40 * 86_400).await;
    let summary = house.sent(MessageKind::Digest).await;
    assert_eq!(summary.len(), 1, "{summary:?}");
    assert_eq!(summary[0].0, "Resumo mensal das atualizações");
    assert!(summary[0].1.starts_with("Atualizações desde "));
    // No sentence is left with a place nobody filled, or without its text.
    for (subject, text) in new.iter().chain(&alerts).chain(&summary) {
        for said in [subject, text] {
            assert!(
                !said.contains(['{', '}']) && !said.contains("updates."),
                "{said}"
            );
        }
    }
}

#[tokio::test]
async fn a_persons_update_goes_through_the_journal_without_settling() {
    let house = House::new().serves(&["notes app 1.2.0 0.13.0 -", "player program 3.0.0 0.13.0 -"]);
    let updates = house.at("0.13.0");
    let scan = updates.scan().await.unwrap();
    for (item, from) in [
        (APP, exact("notes", "1.0.0")),
        (PROGRAM, exact("player", "2.0.0")),
    ] {
        let target = of(&scan, item).candidate.clone().unwrap().target;
        let id: ItemRef = item.parse().unwrap();
        house.shelf.health_reads.store(0, Ordering::SeqCst);
        let planned = updates.apply_now(&operator(), &id).await.unwrap();
        assert_eq!((&planned.from, &planned.to), (&from, &target));
        let run = until_ended(&updates).await;
        assert_eq!(
            (run.state, &run.item),
            (RunState::Succeeded, &id),
            "{run:?}"
        );
        assert_eq!(Updater::current(&*house.shelf, &id).await.unwrap(), target);
        assert_eq!(
            house.shelf.health_reads.load(Ordering::SeqCst),
            2,
            "before the change, and once after"
        );
    }
    let scan = updates.scan().await.unwrap();
    assert!(of(&scan, APP).candidate.is_none());
    let audit = house.store.recent(100).await.unwrap();
    assert!(audit.iter().any(|e| e.action == "updates.run.succeeded"));

    // And back, as for an image.
    let app: ItemRef = APP.parse().unwrap();
    updates.restore_now(&operator(), &app).await.unwrap();
    assert_eq!(until_ended(&updates).await.state, RunState::Succeeded);
    assert_eq!(
        Updater::current(&*house.shelf, &app).await.unwrap(),
        exact("notes", "1.0.0")
    );
}

#[tokio::test]
async fn a_crash_while_applying_is_recovered_as_for_images() {
    let house = House::new().serves(&["notes app 1.2.0 0.13.0 -"]);
    let updates = house.at("0.13.0");
    updates.scan().await.unwrap();
    let app: ItemRef = APP.parse().unwrap();
    let status = updates.item(&app).await.unwrap();
    house.shelf.hang_after_apply.store(true, Ordering::SeqCst);
    let task = tokio::spawn({
        let updates = updates.clone();
        async move { updates.update(&status, Trigger::Window).await }
    });
    for _ in 0..2000 {
        if house.shelf.reached.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    task.abort();
    let _ = task.await;
    house.shelf.hang_after_apply.store(false, Ordering::SeqCst);
    let restarted = house.at("0.13.0");
    let left = restarted.runs(None, 1).await.unwrap();
    assert_eq!(left[0].state, RunState::Applying);
    assert_eq!(restarted.recover().await.unwrap(), 1);
    let run = until_ended(&restarted).await;
    assert_eq!(run.state, RunState::Succeeded, "{run:?}");
    assert_eq!(house.shelf.applied.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn read_only_shows_what_would_be_applied() {
    let mut house = House::new().serves(&["notes app 1.2.0 0.13.0 -"]);
    house.settings.apply = false;
    let updates = house.at("0.13.0");
    let scan = updates.scan().await.unwrap();
    assert!(of(&scan, APP).appliable);
    let app: ItemRef = APP.parse().unwrap();
    let refused = updates.apply_now(&operator(), &app).await.unwrap_err();
    assert_eq!(refused.kind, RefusalKind::ReadOnly);
}

/// The apps `notes`, from the index `home`, and `plain`, installed by hand,
/// for whoever is in `audience`.
async fn installed_apps(audience: &str) -> Arc<Apps> {
    let store = Arc::new(MemoryStore::default());
    for (id, origin) in [("notes", true), ("plain", false)] {
        let manifest = format!(
            "manifest_version = 1\n[app]\nid = \"{id}\"\nversion = \"1.2.0\"\nname = \"App\"\nsection = \"apps\"\nicon = \"apps\"\naudience = \"{audience}\"\nlevels = [\"shortcut\"]\n[entry]\nkind = \"link\"\nurl = \"https://example.org\"\n"
        );
        let app = InstalledApp {
            manifest: Manifest::from_toml(&manifest).unwrap(),
            state: AppState::Enabled,
            grants: Grants::default(),
            ungranted: Vec::new(),
            endpoint: None,
            service: None,
            installed_by: "ana".into(),
            installed_at: 1,
            updated_at: 1,
            revision: 1,
            health: None,
            events_cursor: None,
            origin: origin.then(|| Origin {
                index: "home".into(),
                address: HOME.into(),
                digest: "ab".repeat(32),
            }),
        };
        let secret = "s".to_string();
        assert!(store
            .put_app(AppRecord { app, secret }, None)
            .await
            .unwrap());
    }
    Arc::new(Apps::new(
        store.clone(),
        store,
        Arc::new(ManualClock::new(NOON)),
        AppsSettings {
            platform: Default::default(),
            sections: paapeos_core::sections::SectionCatalog::new(Vec::new()).unwrap(),
            adapters: Vec::new(),
            services: Vec::new(),
            core: "0.13.0".parse().unwrap(),
            limit: Duration::from_secs(1),
            action_limit: ActionLimit::default(),
        },
    ))
}

#[tokio::test]
async fn installed_apps_are_items_named_by_where_they_came_from() {
    let inventory = AppsInventory::new(installed_apps("operator").await);
    let items = inventory.installed().await.unwrap();
    let written: Vec<(String, &Installed)> = items
        .iter()
        .map(|item| (item.item.to_string(), &item.installed))
        .collect();
    let from_home = Installed::App {
        version: "1.2.0".into(),
        exact: format!("notes:1.2.0@sha256:{}", "ab".repeat(32)),
        index: Some("home".into()),
        address: Some(HOME.into()),
    };
    let by_hand = Installed::App {
        version: "1.2.0".into(),
        exact: "plain:1.2.0".into(),
        index: None,
        address: None,
    };
    assert_eq!(
        written,
        [
            (APP.to_string(), &from_home),
            ("app:apps/hand/plain".to_string(), &by_hand),
        ]
    );
}

#[tokio::test]
async fn an_app_kept_from_a_person_is_not_an_item_they_see() {
    let house = House::new().serves(&["notes app 1.2.0 0.13.0 -"]);
    let updates = house.at("0.13.0");
    updates.scan().await.unwrap();
    let app: ItemRef = APP.parse().unwrap();
    updates.apply_now(&operator(), &app).await.unwrap();
    until_ended(&updates).await;
    let viewer = Principal {
        name: "bia".into(),
        role: Role::Viewer,
    };
    // By its audience, when no rule names it; by its rule when one does,
    // for an operator too.
    for (audience, rules, who, sees) in [
        ("operator", "", &viewer, false),
        ("viewer", "", &viewer, true),
        ("operator", "", &operator(), true),
        (
            "viewer",
            "[apps.notes]\npeople = { ana = \"read\" }\n",
            &viewer,
            false,
        ),
        (
            "viewer",
            "[apps.notes]\npeople = { bia = \"read\" }\n",
            &operator(),
            false,
        ),
        (
            "operator",
            "[apps.notes]\npeople = { bia = \"read\" }\n",
            &viewer,
            true,
        ),
    ] {
        let service = Arc::new(
            crate::Service::new(
                crate::Providers::default(),
                Vec::new(),
                Duration::from_secs(1),
            )
            .with_updates(updates.clone())
            .with_apps(installed_apps(audience).await)
            .with_access(toml::from_str(rules).unwrap()),
        );
        let subject = paapeos_core::access::Subject::person(who);
        let view = service.viewed(&service.visible_to(&subject));
        let case = format!("{audience} {rules} {}", who.name);
        let overview = view.updates_overview(Some(who)).await.unwrap();
        let item = overview.indexes[0].entries[0].item.clone();
        assert_eq!(item.is_some(), sees, "{case}");
        let scan = overview.scan.unwrap();
        let listed = scan.items.iter().any(|status| status.installed.item == app);
        assert_eq!(listed, sees, "{case}");
        let runs = view.updates_runs(Some(who), None, 10).await.unwrap();
        assert_eq!(runs.len(), usize::from(sees), "{case}");
    }
}

#[tokio::test]
async fn the_audit_log_tells_who_may_not_act_no_address_of_a_private_index() {
    let private = "https://index.lan.example.org/index.json";
    let added = "https://added.lan.example.org/index.json";
    let mut house = House::new();
    house.settings.sources.index = true;
    house.settings.indexes[0].address = private.into();
    house.shelf.program_of("2.0.0", private);
    house.shelf.put(
        "program:programs/paapeos/tv",
        Installed::Program {
            version: "2.0.0".into(),
            exact: exact("tv", "2.0.0"),
            index: "paapeos".into(),
            address: "https://example.org/latest/index.json".into(),
        },
    );
    house
        .hosts
        .serve(private, &["player program 2.1.0 0.13.0 -"]);
    house.hosts.serve("project", &["tv program 2.1.0 0.13.0 -"]);
    let listed = index("added", &["other program 1.0.0 0.13.0 -"]);
    house.hosts.answer(added, Ok(listed));
    let updates = house.at("0.13.0");
    updates.scan().await.unwrap();
    updates.index_add(&operator(), added).await.unwrap();
    let nobody = "https://nobody.lan.example.org/index.json";
    assert!(updates.index_add(&operator(), nobody).await.is_err());
    // One run of each index fails, naming the file it could not read.
    for (item, why) in [
        (
            PROGRAM,
            "https://index.lan.example.org/player.apk: timed out",
        ),
        (
            "program:programs/paapeos/tv",
            "https://example.org/tv.apk: timed out",
        ),
    ] {
        *house.shelf.refuses.lock().unwrap() = Some(why.into());
        updates
            .apply_now(&operator(), &item.parse().unwrap())
            .await
            .unwrap();
        assert_eq!(until_ended(&updates).await.state, RunState::Failed);
        updates.resume(&operator()).await.unwrap();
    }

    let service = crate::Service::new(
        crate::Providers::default(),
        Vec::new(),
        Duration::from_secs(1),
    )
    .with_audit(house.store.clone())
    .with_updates(updates.clone());
    let viewer = paapeos_core::people::Asker::person(Principal {
        name: "bia".into(),
        role: Role::Viewer,
    });
    let read = |asker: paapeos_core::people::Asker, target: Option<&str>| {
        let filter = paapeos_core::model::AuditFilter {
            target: target.map(str::to_string),
            ..Default::default()
        };
        let service = &service;
        async move {
            match service.audit_for(&asker, &filter, 500).await {
                paapeos_core::Section::Ready(events) => events,
                other => panic!("{other:?}"),
            }
        }
    };
    let ran = |events: &[AuditEvent], item: &str| {
        let of_it =
            |e: &&AuditEvent| e.action == "updates.run.failed" && e.target.starts_with(item);
        events.iter().find(of_it).unwrap().outcome.clone()
    };

    let told = read(viewer.clone(), None).await;
    assert!(!format!("{told:?}").contains("lan.example.org"), "{told:?}");
    // That an index was added, and that a run failed, are still said.
    assert!(told.iter().any(|e| e.action == actions::INDEX_ADD
        && e.target == "an address told to operators"
        && e.outcome == AuditOutcome::Succeeded));
    assert_eq!(
        ran(&told, PROGRAM),
        AuditOutcome::Failed(
            "the change was refused: an address told to operators: timed out".into()
        )
    );
    // The project's own index is told as before.
    assert_eq!(
        ran(&told, "program:programs/paapeos/tv"),
        AuditOutcome::Failed(
            "the change was refused: https://example.org/tv.apk: timed out".into()
        )
    );
    // Nor does asking for the address find it.
    assert!(read(viewer, Some("lan.example.org")).await.is_empty());

    let whole = read(paapeos_core::people::Asker::person(operator()), None).await;
    assert!(whole
        .iter()
        .any(|e| e.action == actions::INDEX_ADD && e.target == added));
    assert_eq!(
        ran(&whole, PROGRAM),
        AuditOutcome::Failed(
            "the change was refused: https://index.lan.example.org/player.apk: timed out".into()
        )
    );
}

#[test]
fn a_file_of_the_project_that_could_not_be_taken_is_named_to_everybody() {
    let at = "https://example.org/tv.apk: timed out";
    let told = |action: &str, target: &str, outcome: AuditOutcome| {
        let mut event = AuditEvent {
            id: String::new(),
            at: String::new(),
            actor: "ana".into(),
            action: action.into(),
            target: target.into(),
            outcome: outcome.clone(),
            operation: None,
            via: None,
            reason: None,
        };
        crate::updates::cut_event(&mut event);
        event.outcome == outcome
    };
    let failed = AuditOutcome::Failed(at.into());
    assert!(told(
        actions::KEEP,
        "tv from the index paapeos",
        failed.clone()
    ));
    assert!(!told(actions::KEEP, "tv from the index home", failed));
    // Who asked may have written an address in their reason.
    let mut event = AuditEvent {
        id: String::new(),
        at: String::new(),
        actor: "ana".into(),
        action: actions::KEEP.into(),
        target: "tv from the index paapeos".into(),
        outcome: AuditOutcome::Succeeded,
        operation: None,
        via: None,
        reason: Some("instead of https://index.lan.example.org/index.json".into()),
    };
    crate::updates::cut_event(&mut event);
    let reason = event.reason.as_deref();
    assert_eq!(reason, Some("instead of an address told to operators"));
    // A refusal may name the private index a program is kept from.
    let refused = AuditOutcome::Refused(at.into());
    assert!(!told(actions::KEEP, "tv from the index paapeos", refused));
}
