//! Programs kept for the house's devices (ADR 59): keeping, updating and
//! forgetting one, what is served, and what a failure or a stopped server
//! leaves on the disk.

use super::*;
use crate::screens::{updates::updates as blocks_of, Texts};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::presentation::ui::{Block, Cell};
use paapeos_core::updates::index::{Index, Offers};
use paapeos_core::updates::settings::IndexEntry;
use paapeos_core::updates::{FileAt, IndexFailure, IndexPlace, ReadIndex, Trust};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Instant;

const PHONE: &str = "program:programs/home/android";
const PLATFORMS: [&str; 2] = ["android-arm64", "android-x86_64"];

/// The bytes of the file of `key` at `version` for `platform`.
fn content(key: &str, version: &str, platform: &str) -> Vec<u8> {
    format!("{key} {version} for {platform}").into_bytes()
}

fn sum(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// An entry `key kind version min`, with a file for each platform.
fn entry(text: &str) -> serde_json::Value {
    let part: Vec<&str> = text.split(' ').collect();
    let (key, version) = (part[0], part[2]);
    let files: Vec<_> = PLATFORMS
        .iter()
        .map(|platform| {
            let bytes = content(key, version, platform);
            serde_json::json!({
                "platform": platform,
                "url": format!("https://example.org/{key}/{version}/{platform}.apk"),
                "size": bytes.len(),
                "sha256": sum(&bytes),
            })
        })
        .collect();
    serde_json::json!({
        "key": key, "kind": part[1], "name": key.to_uppercase(), "version": version,
        "server": {"min": part[3]}, "files": files,
    })
}

/// Hosts of indexes, by id, and of the files they list.
#[derive(Default)]
struct Host {
    indexes: Mutex<BTreeMap<String, Index>>,
    /// The end of the address of a file served as something else.
    damaged: Mutex<Option<String>>,
    /// Files whose download never ends.
    hang: Mutex<Option<String>>,
    reached: AtomicBool,
    saved: Mutex<Vec<String>>,
}

impl Host {
    fn serve(&self, id: &str, entries: &[&str]) {
        self.serve_raw(id, entries.iter().map(|text| entry(text)).collect());
    }

    fn serve_raw(&self, id: &str, entries: Vec<serde_json::Value>) {
        let text = serde_json::json!({"format": 1, "id": id, "name": id, "entries": entries});
        let index = Index::from_json(text.to_string().as_bytes()).unwrap();
        self.indexes.lock().unwrap().insert(id.to_string(), index);
    }

    fn saved(&self) -> usize {
        self.saved.lock().unwrap().len()
    }
}

#[async_trait]
impl Indexes for Host {
    async fn read(&self, place: &IndexPlace) -> Result<ReadIndex, IndexFailure> {
        let address = match place {
            IndexPlace::Other { address } => address.clone(),
            IndexPlace::Release { version } => format!("https://example.org/v{version}"),
            IndexPlace::Project => "https://example.org/paapeos".to_string(),
        };
        let id = address.rsplit('/').next().unwrap();
        let index = self.indexes.lock().unwrap().get(id).cloned();
        Ok(ReadIndex {
            index: index.ok_or_else(|| IndexFailure::Unreachable("not served".into()))?,
            address: match place {
                IndexPlace::Other { .. } => address,
                _ => "https://example.org/paapeos".to_string(),
            },
            trust: Trust::Unsigned,
        })
    }

    async fn bytes(&self, _: &FileAt) -> Result<Vec<u8>, IndexFailure> {
        unreachable!("a program's file is never held in memory")
    }

    async fn save(&self, file: &FileAt, to: &Path) -> Result<(), IndexFailure> {
        let ends = |with: &Mutex<Option<String>>| {
            let with = with.lock().unwrap();
            with.as_ref().is_some_and(|end| file.address.ends_with(end))
        };
        if ends(&self.hang) {
            self.reached.store(true, Ordering::SeqCst);
            std::future::pending::<()>().await;
        }
        let path = file.address.split('?').next().unwrap();
        let part: Vec<&str> = path.rsplit('/').collect();
        let mut bytes = content(part[2], part[1], part[0].trim_end_matches(".apk"));
        if ends(&self.damaged) {
            bytes.push(b'!');
        }
        if sum(&bytes) != file.sha256 {
            return Err(IndexFailure::Mismatch("it is not that file".into()));
        }
        tokio::fs::write(to, bytes).await.unwrap();
        self.saved.lock().unwrap().push(file.address.clone());
        Ok(())
    }
}

struct Shelter {
    host: Arc<Host>,
    store: Arc<MemoryStore>,
    root: PathBuf,
}

impl Drop for Shelter {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Shelter {
    fn new(entries: &[&str]) -> Shelter {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let root =
            std::env::temp_dir().join(format!("paapeos-programs-{}-{number}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let shelter = Shelter {
            host: Arc::default(),
            store: Arc::default(),
            root,
        };
        shelter.host.serve("home", entries);
        shelter
    }

    /// A server started over what the shelter holds.
    fn started_in(&self, directory: Option<PathBuf>) -> Arc<Updates> {
        const SERVER: &str = "0.14.0";
        let programs = Arc::new(Programs::new(
            self.store.clone(),
            Looks::new(self.store.clone(), SERVER),
            Some(self.host.clone()),
            directory,
        ));
        let adapters = Adapters {
            inventories: vec![(
                "programs".into(),
                Arc::new(KeptPrograms(programs.clone())) as Arc<dyn Inventory>,
            )],
            indexes: Some(self.host.clone()),
            updaters: vec![Arc::new(ProgramUpdater(programs.clone()))],
            ..Adapters::default()
        };
        let mut settings = settings(true);
        settings.sources.registries = false;
        settings.indexes = ["home", "other"]
            .map(|id| IndexEntry {
                id: id.into(),
                address: format!("https://example.org/{id}"),
            })
            .into();
        Arc::new(
            Updates::new(
                settings,
                adapters,
                self.store.clone(),
                self.store.clone(),
                Arc::new(ManualClock::new(NOON)),
            )
            .with_version(SERVER)
            .with_programs(programs)
            .with_poll(Duration::from_millis(5))
            .with_settle(Duration::from_secs(3600)),
        )
    }

    /// The same, once it looked at the indexes.
    async fn started(&self) -> Arc<Updates> {
        let updates = self.started_in(Some(self.root.clone()));
        updates.look(true).await.unwrap();
        updates
    }

    /// Every file and directory kept, from the root, sorted.
    fn tree(&self) -> Vec<String> {
        fn walk(root: &Path, at: &Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(at).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(root, &path, found);
                } else {
                    let name = path.strip_prefix(root).unwrap();
                    found.push(name.to_str().unwrap().replace('\\', "/"));
                }
            }
        }
        let mut found = Vec::new();
        walk(&self.root, &self.root, &mut found);
        found.sort();
        found
    }
}

async fn offered(updates: &Updates, key: &str) -> String {
    let programs = updates.programs().unwrap();
    let offer = programs.offer(key, true).await.unwrap();
    offer.version.to_string()
}

fn files(key: &str, versions: &[&str]) -> Vec<String> {
    versions
        .iter()
        .flat_map(|version| PLATFORMS.map(|platform| format!("{key}/{version}/{platform}.apk")))
        .collect()
}

/// Publishes `entries`, looks, and moves the phone's program to them.
async fn update(shelter: &Shelter, updates: &Arc<Updates>, entries: &[&str]) -> Run {
    shelter.host.serve("home", entries);
    updates.scan_now(&operator()).await.unwrap();
    updates
        .apply_now(&operator(), &PHONE.parse().unwrap())
        .await
        .unwrap();
    until_ended(updates).await
}

#[tokio::test]
async fn a_kept_program_is_offered_with_its_files_and_is_an_item() {
    let shelter = Shelter::new(&["android program 1.0.0 0.14.0"]);
    let updates = shelter.started().await;
    let offer = updates.keep(&operator(), "home", "android").await.unwrap();
    assert_eq!(
        (offer.index.as_str(), offer.name.as_str()),
        ("home", "ANDROID")
    );
    assert_eq!(
        offer.files[0].url,
        "/api/v1/updates/programs/android/files/android-arm64"
    );
    let programs = updates.programs().unwrap();
    assert_eq!(programs.offers(true).await.unwrap().programs, [offer]);
    for platform in PLATFORMS {
        let (path, file) = programs.file("android", platform).await.unwrap();
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(bytes, content("android", "1.0.0", platform));
        assert_eq!((file.size, file.sha256), (bytes.len() as u64, sum(&bytes)));
    }
    let scan = updates.last_scan().await.unwrap().unwrap();
    assert_eq!(scan.items[0].installed.item.to_string(), PHONE);
    assert_eq!(scan.items[0].candidate, None);

    // Asked again, nothing is downloaded, unless the files are gone.
    let saved = shelter.host.saved();
    updates.keep(&operator(), "home", "android").await.unwrap();
    assert_eq!(shelter.host.saved(), saved);
    std::fs::remove_file(shelter.root.join("android/1.0.0/android-arm64.apk")).unwrap();
    updates.keep(&operator(), "home", "android").await.unwrap();
    assert_eq!(shelter.tree(), files("android", &["1.0.0"]));

    updates.forget(&operator(), "android").await.unwrap();
    assert!(programs.offers(true).await.unwrap().programs.is_empty());
    assert!(shelter.tree().is_empty());
    assert!(updates.last_scan().await.unwrap().unwrap().items.is_empty());
    let again = updates.forget(&operator(), "android").await.unwrap_err();
    assert_eq!(again.kind, RefusalKind::NotFound);
    let audit = shelter.store.recent(100).await.unwrap();
    for action in [actions::KEEP, actions::FORGET] {
        assert!(audit
            .iter()
            .any(|event| event.action == action && event.outcome == AuditOutcome::Succeeded));
    }
}

#[tokio::test]
async fn what_may_not_be_kept_is_refused_and_nothing_is_downloaded() {
    let shelter = Shelter::new(&[
        "android program 1.0.0 0.14.0",
        "notes app 1.0.0 0.14.0",
        "player program 1.0.0 0.15.0",
    ]);
    shelter
        .host
        .serve("other", &["android program 1.0.0 0.14.0"]);
    let updates = shelter.started().await;
    let viewer = Principal {
        name: "tv".into(),
        role: Role::Viewer,
    };
    for (who, index, key, kind) in [
        (&viewer, "home", "android", RefusalKind::Forbidden),
        (&operator(), "home", "notes", RefusalKind::Invalid),
        (&operator(), "home", "player", RefusalKind::Conflict),
        (&operator(), "home", "missing", RefusalKind::NotFound),
        (&operator(), "home", "../android", RefusalKind::NotFound),
        (&operator(), "nobody", "android", RefusalKind::NotFound),
    ] {
        let refusal = updates.keep(who, index, key).await.unwrap_err();
        assert_eq!(refusal.kind, kind, "{index} {key}: {refusal}");
    }
    assert_eq!(shelter.host.saved(), 0);

    // One program per key, from one index, and a newer version is a run.
    updates.keep(&operator(), "home", "android").await.unwrap();
    let other = updates.keep(&operator(), "other", "android").await;
    assert!(other.unwrap_err().message.contains("forget that one first"));
    shelter
        .host
        .serve("home", &["android program 1.1.0 0.14.0"]);
    updates.look(true).await.unwrap();
    let newer = updates.keep(&operator(), "home", "android").await;
    assert!(newer.unwrap_err().message.contains(PHONE));
    assert_eq!(offered(&updates, "android").await, "1.0.0");
}

#[tokio::test]
async fn a_program_whose_files_are_gone_is_kept_again_at_the_version_offered_now() {
    let shelter = Shelter::new(&["android program 1.0.0 0.14.0"]);
    let updates = shelter.started().await;
    updates.keep(&operator(), "home", "android").await.unwrap();
    std::fs::remove_dir_all(shelter.root.join("android")).unwrap();
    // The index has moved on, and a run does not start on what is not whole.
    let run = update(&shelter, &updates, &["android program 1.1.0 0.14.0"]).await;
    assert_eq!(run.state, RunState::Skipped, "{run:?}");
    updates.keep(&operator(), "home", "android").await.unwrap();
    assert_eq!(offered(&updates, "android").await, "1.1.0");
    assert_eq!(shelter.tree(), files("android", &["1.1.0"]));
}

/// A source of installed things that does not answer.
struct Silent;

#[async_trait]
impl Inventory for Silent {
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>> {
        std::future::pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn forgetting_answers_before_a_client_gives_up_on_a_long_scan() {
    let shelter = Shelter::new(&["android program 1.0.0 0.14.0"]);
    let updates = shelter.started().await;
    updates.keep(&operator(), "home", "android").await.unwrap();
    let programs = updates.programs().unwrap().clone();
    let silent: Arc<dyn Inventory> = Arc::new(Silent);
    let slow = Updates::new(
        settings(true),
        Adapters {
            inventories: vec![("silent".into(), silent)],
            ..Adapters::default()
        },
        shelter.store.clone(),
        shelter.store.clone(),
        Arc::new(ManualClock::new(NOON)),
    );
    let slow = Arc::new(slow.with_programs(programs));
    // The command waits 10 seconds.
    let who = operator();
    let forget = slow.forget(&who, "android");
    let forgotten = tokio::time::timeout(Duration::from_secs(10), forget).await;
    forgotten.expect("the scan is not waited for").unwrap();
}

#[tokio::test]
async fn without_a_state_path_keeping_is_refused_and_says_which_setting() {
    let shelter = Shelter::new(&["android program 1.0.0 0.14.0"]);
    let updates = shelter.started_in(None);
    updates.look(true).await.unwrap();
    updates.programs().unwrap().sweep().await.unwrap();
    let refusal = updates.keep(&operator(), "home", "android").await;
    assert!(refusal.unwrap_err().message.contains("[state] path"));
    assert_eq!(shelter.host.saved(), 0);
}

#[tokio::test]
async fn an_entry_whose_files_have_no_plain_names_of_their_own_is_refused() {
    let shelter = Shelter::new(&[]);
    let named = |urls: [&str; 2]| {
        let mut entry = entry("android program 1.0.0 0.14.0");
        for (file, url) in urls.iter().enumerate() {
            entry["files"][file]["url"] = format!("https://example.org/{url}").into();
        }
        entry
    };
    for urls in [
        ["a/same.apk", "b/SAME.apk"],
        ["a/", "b/x.apk"],
        ["a/%2e%2e%2fx.apk", "b/x.apk"],
        ["a/.hidden", "b/x.apk"],
    ] {
        shelter.host.serve_raw("home", vec![named(urls)]);
        let updates = shelter.started().await;
        let refusal = updates.keep(&operator(), "home", "android").await;
        assert_eq!(refusal.unwrap_err().kind, RefusalKind::Invalid, "{urls:?}");
    }
    assert_eq!(shelter.host.saved(), 0);
}

#[tokio::test]
async fn a_key_or_a_platform_that_is_not_recorded_reaches_no_file() {
    let shelter = Shelter::new(&["android program 1.0.0 0.14.0"]);
    let updates = shelter.started().await;
    updates.keep(&operator(), "home", "android").await.unwrap();
    let programs = updates.programs().unwrap();
    for (key, platform) in [
        ("..", "android-arm64"),
        ("android/1.0.0", "android-arm64"),
        ("../android", "android-arm64"),
        ("", "android-arm64"),
        ("android", "windows-x86_64"),
        ("android", "../1.0.0/android-arm64.apk"),
        ("android", ""),
    ] {
        let refusal = programs.file(key, platform).await.unwrap_err();
        assert_eq!(refusal.kind, RefusalKind::NotFound, "{key:?} {platform:?}");
    }
    assert!(programs.offer("../android", true).await.is_err());
}

#[tokio::test]
async fn an_update_replaces_what_is_offered_and_the_version_before_comes_back() {
    let shelter = Shelter::new(&["android program 1.0.0 0.14.0"]);
    let updates = shelter.started().await;
    updates.keep(&operator(), "home", "android").await.unwrap();
    let run = update(&shelter, &updates, &["android program 1.1.0 0.14.0"]).await;
    assert_eq!(run.state, RunState::Succeeded, "{run:?}");
    assert_eq!(offered(&updates, "android").await, "1.1.0");
    assert_eq!(shelter.tree(), files("android", &["1.0.0", "1.1.0"]));

    // Two versions are kept, no more.
    let run = update(&shelter, &updates, &["android program 1.2.0 0.14.0"]).await;
    assert_eq!(run.state, RunState::Succeeded, "{run:?}");
    assert_eq!(shelter.tree(), files("android", &["1.1.0", "1.2.0"]));

    // The one before is put back from the disk, though no index has it.
    let saved = shelter.host.saved();
    let item: ItemRef = PHONE.parse().unwrap();
    updates.restore_now(&operator(), &item).await.unwrap();
    let back = until_ended(&updates).await;
    assert_eq!(back.state, RunState::Succeeded, "{back:?}");
    assert_eq!(offered(&updates, "android").await, "1.1.0");
    assert_eq!(shelter.host.saved(), saved);
    let updater = ProgramUpdater(updates.programs().unwrap().clone());
    assert_eq!(updater.current(&item).await.unwrap(), back.to);
    // And forward again, the same way.
    updater.apply(&item, &back.from).await.unwrap();
    assert_eq!(offered(&updates, "android").await, "1.2.0");
    assert_eq!(shelter.host.saved(), saved);
    // A version that is neither here nor in the index changes nothing.
    let gone = format!("android:1.0.0@sha256:{}", "ab".repeat(32));
    assert!(updater.apply(&item, &gone).await.is_err());
    assert_eq!(offered(&updates, "android").await, "1.2.0");
}

#[tokio::test]
async fn a_file_that_is_not_the_one_listed_leaves_the_old_version_offered() {
    let shelter = Shelter::new(&["android program 1.0.0 0.14.0"]);
    let updates = shelter.started().await;
    updates.keep(&operator(), "home", "android").await.unwrap();
    // The first file is right and the second is not.
    *shelter.host.damaged.lock().unwrap() = Some("1.1.0/android-x86_64.apk".into());
    let run = update(&shelter, &updates, &["android program 1.1.0 0.14.0"]).await;
    assert_eq!(run.state, RunState::Failed, "{run:?}");
    assert_eq!(offered(&updates, "android").await, "1.0.0");
    assert_eq!(shelter.tree(), files("android", &["1.0.0"]));
    assert_eq!(
        std::fs::read_dir(shelter.root.join("android"))
            .unwrap()
            .count(),
        1,
        "no directory of the download is left"
    );
}

#[tokio::test]
async fn a_server_stopped_while_downloading_still_offers_the_old_version() {
    let shelter = Shelter::new(&["android program 1.0.0 0.14.0"]);
    let updates = shelter.started().await;
    updates.keep(&operator(), "home", "android").await.unwrap();
    *shelter.host.hang.lock().unwrap() = Some("1.1.0/android-x86_64.apk".into());
    shelter
        .host
        .serve("home", &["android program 1.1.0 0.14.0"]);
    updates.scan_now(&operator()).await.unwrap();
    updates
        .apply_now(&operator(), &PHONE.parse().unwrap())
        .await
        .unwrap();
    while !shelter.host.reached.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // What was complete, and what a crash right before the record leaves.
    let root = &shelter.root;
    assert!(root
        .join("android/.incoming-1.1.0/android-arm64.apk")
        .is_file());
    for left in ["android/1.1.0", "gone/1.0.0"] {
        std::fs::create_dir_all(root.join(left)).unwrap();
        std::fs::write(root.join(left).join("left.apk"), "left").unwrap();
    }

    let restarted = shelter.started_in(Some(root.clone()));
    restarted.programs().unwrap().sweep().await.unwrap();
    assert_eq!(shelter.tree(), files("android", &["1.0.0"]));
    assert!(!root.join("gone").exists());
    assert_eq!(restarted.recover().await.unwrap(), 1);
    let run = until_ended(&restarted).await;
    assert_eq!(run.state, RunState::Failed, "{run:?}");
    assert_eq!(offered(&restarted, "android").await, "1.0.0");
}

#[tokio::test]
async fn a_sweep_that_cannot_read_a_record_removes_nothing() {
    let shelter = Shelter::new(&["android program 1.0.0 0.14.0"]);
    let updates = shelter.started().await;
    updates.keep(&operator(), "home", "android").await.unwrap();
    let key = "updates.kept/android";
    shelter.store.put(key, b"{".to_vec()).await.unwrap();
    assert!(updates.programs().unwrap().sweep().await.is_err());
    assert_eq!(shelter.tree(), files("android", &["1.0.0"]));
}

#[tokio::test]
async fn the_screen_links_each_file_and_offers_to_keep_the_others() {
    let shelter = Shelter::new(&[
        "android program 1.0.0 0.14.0",
        "player program 2.0.0 0.14.0",
        "later program 2.0.0 9.0.0",
        "notes app 1.0.0 0.14.0",
    ]);
    let updates = shelter.started().await;
    updates.keep(&operator(), "home", "android").await.unwrap();
    let i18n = I18n::load().unwrap();
    let screen = |updates: Arc<Updates>, who: Option<Principal>| {
        let i18n = &i18n;
        async move {
            let service = crate::Service::new(
                crate::Providers::default(),
                Vec::new(),
                Duration::from_secs(1),
            )
            .with_updates(updates);
            let tx = Texts {
                i18n,
                lang: Lang::En,
                site: "Home lab",
                adapters: &[],
                caller: who.as_ref(),
                asker: &paapeos_core::people::NOBODY,
            };
            // The section draws what the screen does.
            let screen = service.updates_screen(&tx).await;
            assert_eq!(service.section_lead("updates", &tx).await, screen.blocks);
            let alone = blocks_of(&tx, &service.updates_overview(tx.caller).await);
            assert!(screen.blocks.len() > alone.blocks.len());
            screen.blocks
        }
    };
    let cells = |blocks: &[Block]| -> Vec<Cell> {
        blocks
            .iter()
            .filter_map(|block| match block {
                Block::Table { rows, .. } => Some(rows.iter().flatten().cloned()),
                _ => None,
            })
            .flatten()
            .collect()
    };
    let calls = |cells: &[Cell], id: &str| -> Vec<String> {
        cells
            .iter()
            .filter_map(|cell| match cell {
                Cell::Command { command, .. } => serde_json::to_string(command).ok(),
                _ => None,
            })
            .filter(|command| command.contains(id))
            .collect()
    };
    let blocks = screen(updates.clone(), Some(operator())).await;
    assert!(matches!(blocks.last(), Some(Block::Form { .. })));
    let shown = cells(&blocks);
    let links: Vec<_> = shown
        .iter()
        .filter_map(|cell| match cell {
            Cell::Link { url, .. } => Some(url.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        links,
        [
            "/api/v1/updates/programs/android/files/android-arm64",
            "/api/v1/updates/programs/android/files/android-x86_64",
        ]
    );
    let keep = calls(&shown, "updates_keep");
    assert_eq!(keep.len(), 1, "{keep:?}");
    assert!(keep[0].contains("player") && keep[0].contains("not signed"));
    assert_eq!(calls(&shown, "updates_forget").len(), 1);

    // Who may not act has the links and no button.
    let shown = cells(&screen(updates.clone(), None).await);
    assert!(calls(&shown, "updates_").is_empty());
    assert!(shown.iter().any(|cell| matches!(cell, Cell::Link { .. })));

    // With nowhere to keep them, the setting is named.
    let blocks = screen(shelter.started_in(None), Some(operator())).await;
    assert!(blocks
        .iter()
        .any(|block| matches!(block, Block::Notice { text, .. } if text.contains("[state] path"))));
    assert!(calls(&cells(&blocks), "updates_keep").is_empty());
}

#[tokio::test]
async fn the_page_of_a_kept_program_is_told_as_in_the_updates() {
    // The index is read from example.org, and one of the pages is there too.
    let near = "https://example.org/notes/android";
    let far = "https://player.example.com/notes";
    let shelter = Shelter::new(&[]);
    let entries = [("android", near), ("player", far)].map(|(key, page)| {
        let mut listed = entry(&format!("{key} program 1.0.0 0.14.0"));
        listed["page"] = page.into();
        listed
    });
    shelter.host.serve_raw("home", entries.into());
    let updates = shelter.started().await;
    for key in ["android", "player"] {
        updates.keep(&operator(), "home", key).await.unwrap();
    }
    let service = crate::Service::new(
        crate::Providers::default(),
        Vec::new(),
        Duration::from_secs(1),
    )
    .with_updates(updates);
    let i18n = I18n::load().unwrap();
    let viewer = Principal {
        name: "bia".into(),
        role: Role::Viewer,
    };
    for (caller, told) in [
        (None, false),
        (Some(viewer), false),
        (Some(operator()), true),
    ] {
        let caller = caller.as_ref();
        let offers = service.program_offers(caller).await.unwrap().programs;
        let pages: Vec<_> = offers.iter().map(|offer| offer.page.as_deref()).collect();
        assert_eq!(pages, [told.then_some(near), Some(far)], "{caller:?}");
        for offer in &offers {
            let one = service.program_offer(caller, &offer.key).await.unwrap();
            assert_eq!(&one, offer, "{caller:?}");
        }
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "Home lab",
            adapters: &[],
            caller,
            asker: &paapeos_core::people::NOBODY,
        };
        let shown = serde_json::to_string(&service.updates_screen(&tx).await).unwrap();
        assert_eq!(shown.contains(near), told, "{caller:?}: {shown}");
        assert!(shown.contains(far), "{caller:?}: {shown}");
    }
    // What the project's own index gives is told to everybody.
    assert!(!crate::updates::keeps_page("paapeos", near, near, false));
}

impl Host {
    /// The project's index, at `name` (a release's, or the last one's).
    fn serve_project(&self, name: &str, entries: &[&str]) {
        self.serve("paapeos", entries);
        let index = self.indexes.lock().unwrap().remove("paapeos").unwrap();
        self.indexes.lock().unwrap().insert(name.into(), index);
    }
}

fn keeper(shelter: &Shelter, server: &str) -> Programs {
    Programs::new(
        shelter.store.clone(),
        Looks::new(shelter.store.clone(), server),
        Some(shelter.host.clone()),
        Some(shelter.root.clone()),
    )
}

async fn version_kept(programs: &Programs) -> String {
    let offer = programs.offer("android", true).await.unwrap();
    format!("{} {}", offer.index, offer.version)
}

#[tokio::test]
async fn a_server_keeps_the_client_of_its_own_version_by_itself() {
    let shelter = Shelter::new(&[]);
    let host = &shelter.host;
    host.serve_project("v0.14.0", &["android program 0.14.0 0.14.0"]);
    // The last release is another one: its client is not this server's.
    host.serve_project("paapeos", &["android program 0.15.0 0.14.0"]);
    let programs = keeper(&shelter, "0.14.0");
    assert!(programs.keep_own("android").await.unwrap());
    assert_eq!(version_kept(&programs).await, "paapeos 0.14.0");
    assert_eq!(shelter.tree(), files("android", &["0.14.0"]));
    assert!(!programs.releases_away());
    // Kept already: nothing is asked again.
    assert!(!programs.keep_own("android").await.unwrap());
    assert_eq!(host.saved(), 2);

    // The server was upgraded.
    host.serve_project("v0.15.0", &["android program 0.15.0 0.14.0"]);
    let programs = keeper(&shelter, "0.15.0");
    assert!(programs.keep_own("android").await.unwrap());
    assert_eq!(version_kept(&programs).await, "paapeos 0.15.0");
    // One put back to an older server keeps the newer client: an operator
    // may have chosen it.
    let programs = keeper(&shelter, "0.14.0");
    assert!(!programs.keep_own("android").await.unwrap());
    assert_eq!(version_kept(&programs).await, "paapeos 0.15.0");
}

#[tokio::test]
async fn a_client_that_cannot_be_kept_by_itself_says_why_and_changes_nothing() {
    // No way out.
    let shelter = Shelter::new(&["android program 1.0.0 0.14.0"]);
    let programs = keeper(&shelter, "0.14.0");
    let refusal = programs.keep_own("android").await.unwrap_err();
    assert_eq!(refusal.kind, RefusalKind::Unavailable);
    assert!(programs.releases_away());
    assert!(shelter.tree().is_empty());
    // A mirror that holds the last index alone, of another version.
    shelter
        .host
        .serve_project("paapeos", &["android program 0.15.0 0.14.0"]);
    let refusal = programs.keep_own("android").await.unwrap_err();
    assert_eq!(refusal.kind, RefusalKind::NotFound);
    assert!(!programs.releases_away());
    // The same mirror, at this version.
    shelter
        .host
        .serve_project("paapeos", &["android program 0.14.0 0.14.0"]);
    *shelter.host.damaged.lock().unwrap() = Some("android-x86_64.apk".into());
    let refusal = programs.keep_own("android").await.unwrap_err();
    assert_eq!(refusal.kind, RefusalKind::Invalid);
    assert!(programs.offers(true).await.unwrap().programs.is_empty());
    assert!(shelter.tree().is_empty());

    // What an operator kept from another index stays.
    *shelter.host.damaged.lock().unwrap() = None;
    let updates = shelter.started().await;
    updates.keep(&operator(), "home", "android").await.unwrap();
    assert!(!programs.keep_own("android").await.unwrap());
    assert_eq!(version_kept(&programs).await, "home 1.0.0");

    // Nowhere to keep it.
    let nowhere = Programs::new(
        shelter.store.clone(),
        Looks::new(shelter.store.clone(), "0.14.0"),
        Some(shelter.host.clone()),
        None,
    );
    assert!(nowhere.keep_own("android").await.is_err());
}

#[tokio::test]
async fn who_is_not_signed_in_is_offered_the_projects_clients_alone_and_not_for_ever() {
    let shelter = Shelter::new(&["films program 1.0.0 0.14.0"]);
    shelter.host.serve_project(
        "paapeos",
        &[
            "android program 0.14.0 0.14.0",
            "agent program 0.14.0 0.14.0",
        ],
    );
    let updates = shelter.started().await;
    let ana = operator();
    updates.keep(&ana, "home", "films").await.unwrap();
    updates.keep(&ana, "paapeos", "android").await.unwrap();
    updates.keep(&ana, "paapeos", "agent").await.unwrap();
    let service = crate::Service::new(crate::Providers::default(), Vec::new(), Duration::ZERO)
        .with_updates(updates.clone());
    let keys = |offers: Offers| {
        let keys = offers.programs.into_iter().map(|offer| offer.key);
        keys.collect::<Vec<_>>()
    };
    assert_eq!(
        keys(service.program_offers(Some(&ana)).await.unwrap()).len(),
        3
    );
    assert_eq!(keys(service.own_clients().await.unwrap()), ["android"]);

    let programs = service.programs().unwrap();
    let start = Instant::now();
    let at = |seconds: u64| start + Duration::from_secs(seconds);
    for _ in 0..6 {
        assert!(programs.may_download_at("192.0.2.20", at(0)));
    }
    assert!(!programs.may_download_at("192.0.2.20", at(0)));
    assert!(programs.may_download_at("192.0.2.21", at(0)));
    // The next minute, and until the hour's thirty are used up.
    for minute in 1..5 {
        for _ in 0..6 {
            assert!(programs.may_download_at("192.0.2.20", at(minute * 60)));
        }
    }
    assert!(!programs.may_download_at("192.0.2.20", at(300)));
    assert!(programs.may_download_at("192.0.2.20", at(3601)));
}
