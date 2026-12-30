//! Writing files: who may, that nothing is replaced nor lost, that nothing
//! half done has a name, and that what is thrown away comes back.

use super::*;
use crate::files::{Announced, CopyOrder};
use paapeos_core::credentials::ActorKind;
use paapeos_core::files::{Chunk, Holder, Listing, Writing, CHUNK_MAX, PIECE_MAX};
use paapeos_core::model::{Principal, Role};
use paapeos_core::people::OwnGrant;
use paapeos_core::ports::{Pieces, ProviderResult, Providers};
use paapeos_store::MemoryStore;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

/// A file, or a folder.
#[derive(Clone)]
enum Node {
    Folder,
    File(Vec<u8>, u64),
}

/// A disk held in memory, read and written.
#[derive(Default)]
struct Disk {
    nodes: Mutex<BTreeMap<String, Node>>,
    /// Names that differ only by case are the same name.
    ignores_case: bool,
    /// The account may only read.
    denied: AtomicBool,
    /// The next rename is done, and its answer is lost.
    loses_answer: AtomicBool,
    /// Writes left before the disk is full, when set.
    room: Mutex<Option<usize>>,
    writes: AtomicUsize,
}

impl Disk {
    fn with(files: &[(&str, &[u8])]) -> Disk {
        let disk = Disk::default();
        for (path, bytes) in files {
            let mut above = String::new();
            for name in path
                .split('/')
                .rev()
                .skip(1)
                .collect::<Vec<_>>()
                .iter()
                .rev()
            {
                above = if above.is_empty() {
                    (*name).to_string()
                } else {
                    format!("{above}/{name}")
                };
                disk.nodes
                    .lock()
                    .unwrap()
                    .insert(above.clone(), Node::Folder);
            }
            disk.nodes.lock().unwrap().insert(
                (*path).to_string(),
                Node::File(bytes.to_vec(), 1_700_000_000),
            );
        }
        disk
    }

    fn key(&self, path: &RelPath) -> Option<String> {
        let nodes = self.nodes.lock().unwrap();
        let same = |key: &&String| {
            if self.ignores_case {
                key.to_lowercase() == path.as_str().to_lowercase()
            } else {
                key.as_str() == path.as_str()
            }
        };
        nodes.keys().find(same).cloned()
    }

    fn missing() -> ProviderError {
        ProviderError::NotFound("disk: no such entry".into())
    }

    fn may_write(&self) -> WriteResult<()> {
        if self.denied.load(Ordering::SeqCst) {
            return Err(WriteError::Denied);
        }
        Ok(())
    }

    fn make(&self, path: &RelPath, node: Node) -> WriteResult<()> {
        self.may_write()?;
        if self.key(path).is_some() {
            return Err(WriteError::Exists);
        }
        let parent = path.parent().unwrap();
        if !parent.is_root() && self.key(&parent).is_none() {
            return Err(Disk::missing().into());
        }
        self.nodes
            .lock()
            .unwrap()
            .insert(path.as_str().to_string(), node);
        Ok(())
    }

    /// Every file and folder, by path, what paapeOS keeps left out.
    fn seen(&self) -> Vec<String> {
        let nodes = self.nodes.lock().unwrap();
        nodes
            .keys()
            .filter(|key| !key.starts_with(OWN_FOLDER))
            .cloned()
            .collect()
    }

    fn holds(&self, bytes: &[u8]) -> bool {
        let nodes = self.nodes.lock().unwrap();
        nodes
            .values()
            .any(|node| matches!(node, Node::File(held, _) if held == bytes))
    }

    fn file(&self, path: &str) -> Option<Vec<u8>> {
        match self.nodes.lock().unwrap().get(path) {
            Some(Node::File(bytes, _)) => Some(bytes.clone()),
            _ => None,
        }
    }
}

#[paapeos_core::async_trait]
impl FileLibrary for Disk {
    async fn item(&self, path: &RelPath) -> ProviderResult<Entry> {
        if path.is_root() {
            return Ok(Entry::folder(path.clone(), None));
        }
        let key = self.key(path).ok_or_else(Disk::missing)?;
        match &self.nodes.lock().unwrap()[&key] {
            Node::Folder => Ok(Entry::folder(path.clone(), None)),
            Node::File(bytes, at) => Ok(Entry::file(
                path.clone(),
                bytes.len() as u64,
                Some(time::rfc3339(*at)),
            )),
        }
    }

    async fn list(&self, path: &RelPath, offset: usize, limit: usize) -> ProviderResult<Listing> {
        if !self.item(path).await?.is_folder() {
            return Err(Disk::missing());
        }
        let keys: Vec<String> = self.nodes.lock().unwrap().keys().cloned().collect();
        let mut entries = Vec::new();
        for key in keys {
            let at = RelPath::parse(&key).unwrap();
            if at.parent().as_ref() == Some(path) {
                entries.push(self.item(&at).await?);
            }
        }
        Ok(Listing::page(entries, offset, limit, false))
    }

    async fn read(&self, path: &RelPath, offset: u64, length: usize) -> ProviderResult<Chunk> {
        let key = self.key(path).ok_or_else(Disk::missing)?;
        match &self.nodes.lock().unwrap()[&key] {
            Node::Folder => Err(Disk::missing()),
            Node::File(bytes, at) => {
                let start = usize::try_from(offset).unwrap().min(bytes.len());
                let end = (start + length.min(CHUNK_MAX)).min(bytes.len());
                Ok(Chunk {
                    bytes: bytes[start..end].to_vec(),
                    size: bytes.len() as u64,
                    modified: Some(time::rfc3339(*at)),
                })
            }
        }
    }
}

#[paapeos_core::async_trait]
impl FileEditor for Disk {
    async fn make_folder(&self, path: &RelPath) -> WriteResult<()> {
        self.make(path, Node::Folder)
    }

    async fn make_file(&self, path: &RelPath) -> WriteResult<()> {
        self.make(path, Node::File(Vec::new(), time::now_unix()))
    }

    async fn write(&self, path: &RelPath, offset: u64, piece: Vec<u8>) -> WriteResult<()> {
        self.may_write()?;
        assert!(piece.len() <= PIECE_MAX, "a piece over PIECE_MAX");
        self.writes.fetch_add(1, Ordering::SeqCst);
        if let Some(room) = self.room.lock().unwrap().as_mut() {
            *room = room.checked_sub(1).ok_or(WriteError::Full)?;
        }
        let key = self.key(path).ok_or_else(Disk::missing)?;
        match self.nodes.lock().unwrap().get_mut(&key) {
            Some(Node::File(bytes, _)) => {
                let start = usize::try_from(offset).unwrap();
                assert!(start <= bytes.len(), "a hole in a file");
                bytes.truncate(start.max(bytes.len().min(start + piece.len())));
                bytes.splice(start.., piece);
                Ok(())
            }
            _ => Err(Disk::missing().into()),
        }
    }

    async fn copy(
        &self,
        from: &RelPath,
        to: &RelPath,
        offset: u64,
        length: u64,
    ) -> WriteResult<()> {
        let bytes = self.file(from.as_str()).ok_or_else(Disk::missing)?;
        let start = usize::try_from(offset).unwrap();
        let end = start + usize::try_from(length).unwrap();
        self.write(to, offset, bytes[start..end].to_vec()).await
    }

    async fn seal(&self, path: &RelPath, modified: Option<u64>) -> WriteResult<()> {
        if let (Some(Node::File(_, at)), Some(modified)) =
            (self.nodes.lock().unwrap().get_mut(path.as_str()), modified)
        {
            *at = modified;
        }
        Ok(())
    }

    async fn rename(&self, from: &RelPath, to: &RelPath) -> WriteResult<()> {
        self.may_write()?;
        let old = self.key(from).ok_or_else(Disk::missing)?;
        if self.key(to).is_some() {
            return Err(WriteError::Exists);
        }
        let parent = to.parent().unwrap();
        if !parent.is_root() && self.key(&parent).is_none() {
            return Err(Disk::missing().into());
        }
        let mut nodes = self.nodes.lock().unwrap();
        let moved: Vec<String> = nodes
            .keys()
            .filter(|key| **key == old || key.starts_with(&format!("{old}/")))
            .cloned()
            .collect();
        for key in moved {
            let node = nodes.remove(&key).unwrap();
            nodes.insert(format!("{to}{}", &key[old.len()..]), node);
        }
        drop(nodes);
        if self.loses_answer.swap(false, Ordering::SeqCst) {
            return Err(ProviderError::Unreachable("disk: gone".into()).into());
        }
        Ok(())
    }

    async fn erase(&self, path: &RelPath) -> WriteResult<()> {
        self.may_write()?;
        assert!(
            path.components().next() == Some(OWN_FOLDER) && path.depth() > 1,
            "only what paapeOS keeps is erased, not {path}"
        );
        self.nodes
            .lock()
            .unwrap()
            .retain(|key, _| key != path.as_str() && !key.starts_with(&format!("{path}/")));
        Ok(())
    }
}

fn rights(words: &[&str]) -> BTreeSet<FileRight> {
    FileRight::parse_all(&words.iter().map(ToString::to_string).collect::<Vec<_>>()).unwrap()
}

fn source(
    service: &str,
    readers: &[&str],
    disk: &Arc<Disk>,
    writers: &[(&str, &[&str])],
    agents: &[(&str, &[&str])],
) -> FileSource {
    let table = |named: &[(&str, &[&str])]| -> BTreeMap<String, BTreeSet<FileRight>> {
        named
            .iter()
            .map(|(who, words)| ((*who).to_string(), rights(words)))
            .collect()
    };
    FileSource {
        service: service.into(),
        name: service.to_uppercase(),
        holder: Holder::Shared(readers.iter().map(ToString::to_string).collect()),
        library: disk.clone(),
        writing: (!writers.is_empty()).then(|| Writing {
            editor: disk.clone(),
            people: table(writers),
            programs: table(agents),
        }),
    }
}

fn person(name: &str) -> Asker {
    Asker::person(Principal {
        name: name.into(),
        role: Role::Member,
    })
}

/// A program Ana granted her files.
fn anas_program() -> Asker {
    Asker::program(
        Principal {
            name: "helper".into(),
            role: Role::Viewer,
        },
        ActorKind::Agent,
        Some(OwnGrant {
            person: "ana".into(),
            reads: vec![Own::Files],
        }),
    )
}

struct Lab {
    home: Arc<Disk>,
    away: Arc<Disk>,
    store: Arc<MemoryStore>,
    service: Service,
}

const HELD: &[(&str, &[u8])] = &[
    ("docs/plan.txt", b"the plan"),
    ("docs/old/notes.txt", b"notes"),
    ("photo.jpg", b"a photo"),
];

/// Ana writes `home` and `away`; Bruno only sends to `home`; Carla reads
/// `home`. Ana's programs may send and make folders in `home`.
fn lab_on(home: Disk) -> Lab {
    let (home, away) = (Arc::new(home), Arc::new(Disk::default()));
    let store = Arc::new(MemoryStore::default());
    let service = Service::new(
        Providers {
            files: vec![
                source(
                    "home",
                    &["ana", "bruno", "carla"],
                    &home,
                    &[("ana", &["all"]), ("bruno", &["upload"])],
                    &[("ana", &["upload", "new_folder"])],
                ),
                source("away", &["ana"], &away, &[("ana", &["all"])], &[]),
                source("still", &["ana"], &Arc::new(Disk::with(HELD)), &[], &[]),
            ],
            ..Providers::default()
        },
        Vec::new(),
        Duration::from_secs(2),
    )
    .with_audit(store.clone())
    .with_state(store.clone());
    Lab {
        home,
        away,
        store,
        service,
    }
}

fn lab() -> Lab {
    lab_on(Disk::with(HELD))
}

fn kind<T: std::fmt::Debug>(done: Finished<T>) -> FilesRefusalKind {
    done.expect_err("refused").kind
}

struct Parts(VecDeque<ProviderResult<Vec<u8>>>);

impl Parts {
    fn of(parts: &[&[u8]]) -> Parts {
        Parts(parts.iter().map(|part| Ok(part.to_vec())).collect())
    }

    fn cut(mut self) -> Parts {
        self.0
            .push_back(Err(ProviderError::Unreachable("cut".into())));
        self
    }
}

#[paapeos_core::async_trait]
impl Pieces for Parts {
    async fn next(&mut self) -> ProviderResult<Option<Vec<u8>>> {
        self.0.pop_front().transpose()
    }
}

fn announced(path: &str, size: usize, if_exists: IfExists) -> Announced {
    Announced {
        source: "home".into(),
        path: path.into(),
        size: size as u64,
        modified: Some("2026-01-02T03:04:05Z".into()),
        if_exists,
    }
}

fn order(path: &str, to: Option<&str>, folder: &str, if_exists: IfExists) -> CopyOrder {
    CopyOrder {
        source: "home".into(),
        path: path.into(),
        to_source: to.map(str::to_string),
        folder: folder.into(),
        if_exists,
    }
}

#[tokio::test]
async fn a_source_is_read_only_until_it_is_written_who_may_do_what() {
    let lab = lab();
    let service = &lab.service;
    // Nobody writes `still`; Carla only reads `home`; it is as if `away`
    // were not there for Bruno.
    let made = service
        .file_new_folder(&person("ana"), "still", "new")
        .await;
    let why = made.unwrap_err();
    assert_eq!(why.kind, FilesRefusalKind::ReadOnly);
    assert!(why.message.contains("options.writers"), "{why}");
    for who in ["bruno", "carla"] {
        let who = person(who);
        let none = IfExists::Refuse;
        assert_eq!(
            kind(service.file_new_folder(&who, "home", "new").await),
            FilesRefusalKind::ReadOnly
        );
        assert_eq!(
            kind(
                service
                    .file_rename(&who, "home", "photo.jpg", "b.jpg", none)
                    .await
            ),
            FilesRefusalKind::ReadOnly
        );
        assert_eq!(
            kind(
                service
                    .file_move(&who, "home", "photo.jpg", "docs", none)
                    .await
            ),
            FilesRefusalKind::ReadOnly
        );
        assert_eq!(
            kind(service.file_trash(&who, "home", "photo.jpg").await),
            FilesRefusalKind::ReadOnly
        );
        assert!(service.file_erase(&who, "home", None).is_err());
        assert_eq!(
            kind(service.file_new_folder(&who, "away", "new").await),
            FilesRefusalKind::NotFound
        );
    }
    let send = announced("docs/new.txt", 3, IfExists::Refuse);
    assert!(service
        .file_upload_open(&person("bruno"), &send)
        .await
        .is_ok());
    assert!(service
        .file_upload_open(&person("carla"), &send)
        .await
        .is_err());
    // Replacing throws away, which Bruno may not.
    let over = announced("docs/plan.txt", 3, IfExists::Replace);
    assert_eq!(
        kind(service.file_upload_open(&person("bruno"), &over).await),
        FilesRefusalKind::ReadOnly
    );

    // A program does what is said for the programs of its person, and says
    // who it is.
    let helper = anas_program();
    assert!(service
        .file_new_folder(&helper, "home", "made")
        .await
        .is_ok());
    let why = service.file_trash(&helper, "home", "photo.jpg").await;
    let why = why.unwrap_err();
    assert_eq!(why.kind, FilesRefusalKind::ReadOnly);
    assert!(why.message.contains("options.agents"), "{why}");
    let mut ungranted = helper.clone();
    ungranted.grant = None;
    assert_eq!(
        kind(service.file_new_folder(&ungranted, "home", "x").await),
        FilesRefusalKind::NotFound
    );

    // Each reads what they may do with their roots.
    let view = service.files(&person("ana")).await;
    let home = view.roots.iter().find(|root| root.service == "home");
    assert_eq!(home.unwrap().rights.len(), FileRight::ALL.len());
    let still = view.roots.iter().find(|root| root.service == "still");
    assert!(still.unwrap().rights.is_empty());
    let view = service.files(&helper).await;
    let home = view.roots.iter().find(|root| root.service == "home");
    assert_eq!(
        home.unwrap().rights,
        [FileRight::NewFolder, FileRight::Upload]
    );

    // The audit log says who, what and in which source, never which file.
    let events = lab.store.recent(100).await.unwrap();
    assert!(events
        .iter()
        .any(|event| event.actor == "helper" && event.action == audited::NEW_FOLDER));
    for event in &events {
        let told = format!("{event:?}");
        assert!(!told.contains("photo") && !told.contains("made"), "{told}");
    }
}

#[tokio::test]
async fn nothing_is_replaced_in_silence() {
    let lab = lab();
    let (service, ana) = (&lab.service, person("ana"));
    for refused in [
        service.file_new_folder(&ana, "home", "docs").await,
        service
            .file_rename(&ana, "home", "docs/old", "plan.txt", IfExists::Refuse)
            .await,
        {
            service
                .file_new_folder(&ana, "home", "docs/photo.jpg")
                .await
                .unwrap();
            service
                .file_move(&ana, "home", "photo.jpg", "docs", IfExists::Refuse)
                .await
        },
    ] {
        assert_eq!(kind(refused), FilesRefusalKind::Exists);
    }
    assert_eq!(lab.home.file("docs/plan.txt").unwrap(), b"the plan");

    let both = service
        .file_move(&ana, "home", "photo.jpg", "docs", IfExists::KeepBoth)
        .await
        .unwrap();
    assert_eq!(both.entry.path.as_str(), "docs/photo (2).jpg");

    // Replacing keeps what was there, in the trash.
    let placed = service
        .file_rename(
            &ana,
            "home",
            "docs/photo (2).jpg",
            "plan.txt",
            IfExists::Replace,
        )
        .await
        .unwrap();
    assert_eq!(lab.home.file("docs/plan.txt").unwrap(), b"a photo");
    let trash = service
        .file_trash_list(&ana, "home", 0, None)
        .await
        .unwrap();
    assert_eq!(trash.trashed.len(), 1);
    assert_eq!(Some(&trash.trashed[0].id), placed.replaced.as_ref());
    let back = service
        .file_restore(&ana, "home", &trash.trashed[0].id, IfExists::KeepBoth)
        .await
        .unwrap();
    assert_eq!(back.entry.path.as_str(), "docs/plan (2).txt");
    assert_eq!(lab.home.file("docs/plan (2).txt").unwrap(), b"the plan");
}

#[tokio::test]
async fn names_and_places_that_make_no_sense_are_refused() {
    let lab = lab();
    let (service, ana) = (&lab.service, person("ana"));
    for name in ["", "..", "a/b", "what?", "ends.", ".paapeos"] {
        let done = service
            .file_rename(&ana, "home", "photo.jpg", name, IfExists::Refuse)
            .await;
        assert_eq!(kind(done), FilesRefusalKind::Invalid, "{name:?}");
    }
    let into_itself = service
        .file_move(&ana, "home", "docs", "docs/old", IfExists::Refuse)
        .await;
    assert_eq!(kind(into_itself), FilesRefusalKind::Invalid);
    assert_eq!(
        kind(service.file_trash(&ana, "home", "").await),
        FilesRefusalKind::Invalid
    );
    // What paapeOS keeps is reached by no path, however it is written.
    service.file_trash(&ana, "home", "photo.jpg").await.unwrap();
    for path in [".paapeos", ".PAAPEOS/trash", "docs/../.paapeos"] {
        assert!(service
            .file_folder(&ana, "home", path, 0, None)
            .await
            .is_err());
        assert!(service.file_trash(&ana, "home", path).await.is_err());
        assert!(service
            .file_move(&ana, "home", "docs", path, IfExists::Refuse)
            .await
            .is_err());
    }
    let found = service.file_search(&ana, "photo").await.unwrap();
    assert!(found.found.iter().all(|one| one.service != "home"));
    let top = service
        .file_folder(&ana, "home", "", 0, None)
        .await
        .unwrap();
    assert_eq!(top.listing.total, 1);
}

#[tokio::test]
async fn the_case_of_a_name_changes_where_case_is_ignored_too() {
    let mut home = Disk::with(HELD);
    home.ignores_case = true;
    let lab = lab_on(home);
    let ana = person("ana");
    let done = lab
        .service
        .file_rename(&ana, "home", "photo.jpg", "Photo.JPG", IfExists::Refuse)
        .await
        .unwrap();
    assert_eq!(done.entry.name, "Photo.JPG");
    assert_eq!(
        lab.home
            .seen()
            .iter()
            .filter(|p| p.contains("hoto"))
            .count(),
        1
    );
    let trash = lab.service.file_trash_list(&ana, "home", 0, None).await;
    assert_eq!(trash.unwrap().total, 0);
}

#[tokio::test]
async fn what_is_thrown_away_comes_back_until_its_days_end() {
    let lab = lab();
    let (service, ana) = (&lab.service, person("ana"));
    let thrown = service.file_trash(&ana, "home", "docs/old").await.unwrap();
    assert!(!lab.home.seen().contains(&"docs/old".to_string()));
    service.file_trash(&ana, "home", "photo.jpg").await.unwrap();
    // Whoever reads the source reads its trash; the newest is first.
    let trash = service
        .file_trash_list(&person("carla"), "home", 0, Some(1))
        .await
        .unwrap();
    assert_eq!((trash.total, trash.trashed.len()), (2, 1));
    assert_eq!(trash.trashed[0].entry.path.as_str(), "photo.jpg");
    assert_eq!(trash.trashed[0].by, "ana");
    let second = service
        .file_trash_list(&ana, "home", 1, Some(5))
        .await
        .unwrap();
    assert_eq!(second.trashed.len(), 1);
    assert_eq!(second.trashed[0].id, thrown.id);
    assert_eq!(
        kind(
            service
                .file_restore(&person("bruno"), "home", &thrown.id, IfExists::Refuse)
                .await
        ),
        FilesRefusalKind::ReadOnly
    );

    // Its folder is gone meanwhile, and is made again.
    service.file_trash(&ana, "home", "docs").await.unwrap();
    let back = service
        .file_restore(&ana, "home", &thrown.id, IfExists::Refuse)
        .await
        .unwrap();
    assert_eq!(back.entry.path.as_str(), "docs/old");
    assert_eq!(lab.home.file("docs/old/notes.txt").unwrap(), b"notes");
    let again = service
        .file_restore(&ana, "home", &thrown.id, IfExists::Refuse)
        .await;
    assert_eq!(kind(again), FilesRefusalKind::NotFound);

    // Nothing goes before its days end, all of it after.
    let now = time::now_unix();
    service.sweep_files(now + (TRASH_DAYS - 1) * DAY).await;
    assert!(lab.home.holds(b"a photo") && lab.home.holds(b"the plan"));
    service.sweep_files(now + (TRASH_DAYS + 1) * DAY).await;
    assert!(!lab.home.holds(b"a photo") && !lab.home.holds(b"the plan"));
    assert!(lab.home.holds(b"notes"));
    let events = lab.store.recent(100).await.unwrap();
    assert!(events
        .iter()
        .any(|event| event.actor == ITSELF && event.action == audited::EXPIRE));
}

#[tokio::test]
async fn erasing_takes_only_what_is_in_the_trash() {
    let lab = lab();
    let (service, ana) = (&lab.service, person("ana"));
    let one = service.file_trash(&ana, "home", "photo.jpg").await.unwrap();
    service.file_trash(&ana, "home", "docs/old").await.unwrap();
    for id in ["", "../..", "docs", &new_id()] {
        let gone = match service.file_erase(&ana, "home", Some(id)) {
            Ok(erase) => erase.await,
            Err(why) => Err(why),
        };
        assert_eq!(kind(gone), FilesRefusalKind::NotFound, "{id}");
    }
    let erase = service.file_erase(&ana, "home", Some(&one.id)).unwrap();
    assert_eq!(erase.await.unwrap(), 1);
    assert!(!lab.home.holds(b"a photo") && lab.home.holds(b"notes"));
    let rest = service.file_erase(&ana, "home", None).unwrap();
    assert_eq!(rest.await.unwrap(), 1);
    assert!(!lab.home.holds(b"notes") && lab.home.holds(b"the plan"));
}

#[tokio::test]
async fn an_answer_that_was_lost_loses_no_file() {
    let lab = lab();
    let (service, ana) = (&lab.service, person("ana"));
    lab.home.loses_answer.store(true, Ordering::SeqCst);
    let thrown = service.file_trash(&ana, "home", "photo.jpg").await;
    assert_eq!(kind(thrown), FilesRefusalKind::Failed);
    // It was thrown away after all: it is in the trash, with its note.
    assert!(lab.home.holds(b"a photo"));
    let trash = service
        .file_trash_list(&ana, "home", 0, None)
        .await
        .unwrap();
    assert_eq!(trash.trashed[0].entry.path.as_str(), "photo.jpg");
}

#[tokio::test]
async fn a_storage_that_only_reads_is_said_to_be_the_one_that_refused() {
    let lab = lab();
    lab.home.denied.store(true, Ordering::SeqCst);
    let ana = person("ana");
    for why in [
        lab.service
            .file_new_folder(&ana, "home", "new")
            .await
            .unwrap_err(),
        lab.service
            .file_trash(&ana, "home", "photo.jpg")
            .await
            .unwrap_err(),
    ] {
        assert_eq!(why.kind, FilesRefusalKind::StorageReadOnly);
        assert!(why.message.contains("the account"), "{why}");
    }
}

#[tokio::test]
async fn an_upload_goes_on_where_it_stopped_and_has_its_name_only_when_whole() {
    let lab = lab();
    let (service, bruno) = (&lab.service, person("bruno"));
    let whole: Vec<u8> = (0..PIECE_MAX * 2 + 10).map(|i| (i % 251) as u8).collect();
    let open = service
        .file_upload_open(
            &bruno,
            &announced("docs/film.mkv", whole.len(), IfExists::Refuse),
        )
        .await
        .unwrap();
    assert_eq!((open.received, open.size), (0, whole.len() as u64));

    // The connection falls in the middle of a part: what came is kept.
    let first = PIECE_MAX + 100;
    let mut cut = Parts::of(&[&whole[..first]]).cut();
    let done = service
        .file_upload_part(&bruno, "home", &open.id, 0, &mut cut)
        .await;
    assert_eq!(kind(done), FilesRefusalKind::OutOfStep);
    let at = service.file_upload(&bruno, "home", &open.id).await.unwrap();
    assert_eq!(at.received, first as u64);
    assert!(lab.home.file("docs/film.mkv").is_none());
    assert_eq!(
        service.file_uploads(&bruno, "home").await.unwrap().uploads,
        [at]
    );

    // It is Bruno's alone, goes on only from there, and ends only whole.
    let ana = person("ana");
    assert_eq!(
        kind(service.file_upload(&ana, "home", &open.id).await),
        FilesRefusalKind::NotFound
    );
    for wrong in [0, first as u64 + 1] {
        let done = service
            .file_upload_part(&bruno, "home", &open.id, wrong, &mut Parts::of(&[b"x"]))
            .await;
        assert_eq!(kind(done), FilesRefusalKind::OutOfStep);
    }
    assert_eq!(
        kind(
            service
                .file_upload_finish(&bruno, "home", &open.id, None)
                .await
        ),
        FilesRefusalKind::OutOfStep
    );
    let part = service
        .file_upload_part(
            &bruno,
            "home",
            &open.id,
            first as u64,
            &mut Parts::of(&[&whole[first..]]),
        )
        .await
        .unwrap();
    assert_eq!(part.received, part.size);
    let long = service
        .file_upload_part(&bruno, "home", &open.id, part.size, &mut Parts::of(&[b"x"]))
        .await;
    assert_eq!(kind(long), FilesRefusalKind::Invalid);

    // The name was taken meanwhile: the upload waits for another answer.
    service
        .file_new_folder(&ana, "home", "docs/film.mkv")
        .await
        .unwrap();
    let taken = service
        .file_upload_finish(&bruno, "home", &open.id, None)
        .await;
    assert_eq!(kind(taken), FilesRefusalKind::Exists);
    let placed = service
        .file_upload_finish(&bruno, "home", &open.id, Some(IfExists::KeepBoth))
        .await
        .unwrap();
    assert_eq!(placed.entry.path.as_str(), "docs/film (2).mkv");
    assert_eq!(
        placed.entry.modified.as_deref(),
        Some("2026-01-02T03:04:05Z")
    );
    assert!(lab.home.file("docs/film (2).mkv").unwrap() == whole);
    assert!(service
        .file_uploads(&bruno, "home")
        .await
        .unwrap()
        .uploads
        .is_empty());
}

#[tokio::test]
async fn an_upload_that_is_dropped_or_left_leaves_nothing() {
    let lab = lab();
    let (service, bruno) = (&lab.service, person("bruno"));
    let mut ids = Vec::new();
    for name in ["docs/a", "docs/b"] {
        let open = service
            .file_upload_open(&bruno, &announced(name, 9, IfExists::Refuse))
            .await
            .unwrap();
        service
            .file_upload_part(&bruno, "home", &open.id, 0, &mut Parts::of(&[b"half"]))
            .await
            .unwrap();
        ids.push(open.id);
    }
    service
        .file_upload_cancel(&bruno, "home", &ids[0])
        .await
        .unwrap();
    assert!(service.file_upload(&bruno, "home", &ids[0]).await.is_err());
    let now = time::now_unix();
    service.sweep_files(now + (UPLOAD_DAYS - 1) * DAY).await;
    assert!(service.file_upload(&bruno, "home", &ids[1]).await.is_ok());
    service.sweep_files(now + (UPLOAD_DAYS + 1) * DAY).await;
    assert!(service.file_upload(&bruno, "home", &ids[1]).await.is_err());
    assert!(!lab.home.holds(b"half"));
}

#[tokio::test]
async fn a_folder_is_copied_whole_or_not_at_all() {
    let lab = lab();
    let (service, ana) = (&lab.service, person("ana"));
    let seen = Mutex::new(Vec::new());
    let copy = service
        .file_copy(
            &ana,
            &order("docs", Some("away"), "", IfExists::Refuse),
            false,
        )
        .await
        .unwrap();
    let placed = copy
        .run(None, |progress| seen.lock().unwrap().push(progress))
        .await
        .unwrap();
    assert_eq!(placed.service, "away");
    assert_eq!(lab.away.file("docs/old/notes.txt").unwrap(), b"notes");
    assert_eq!(lab.home.file("docs/old/notes.txt").unwrap(), b"notes");
    let last = *seen.lock().unwrap().last().unwrap();
    assert_eq!((last.files_done, last.files), (2, 2));
    assert_eq!((last.bytes_done, last.bytes), (13, 13));

    // Again: the name is taken, which is said before anything is copied.
    let writes = lab.away.writes.load(Ordering::SeqCst);
    let again = service
        .file_copy(
            &ana,
            &order("docs", Some("away"), "", IfExists::Refuse),
            false,
        )
        .await;
    assert_eq!(again.err().unwrap().kind, FilesRefusalKind::Exists);
    assert_eq!(lab.away.writes.load(Ordering::SeqCst), writes);

    // The disk fills in the middle: nothing is left, under any name.
    *lab.away.room.lock().unwrap() = Some(1);
    let copy = service
        .file_copy(
            &ana,
            &order("docs", Some("away"), "", IfExists::KeepBoth),
            false,
        )
        .await
        .unwrap();
    assert_eq!(kind(copy.run(None, |_| {}).await), FilesRefusalKind::Full);
    let nodes = lab.away.nodes.lock().unwrap().len();
    assert_eq!(lab.away.seen().len(), 4);
    // What is left besides is the empty folder things come in by.
    assert_eq!(nodes, 4 + 2);
}

#[tokio::test]
async fn a_copy_beside_the_original_and_one_that_is_stopped() {
    let lab = lab();
    let (service, ana) = (&lab.service, person("ana"));
    let copy = service
        .file_copy(
            &ana,
            &order("photo.jpg", None, "", IfExists::KeepBoth),
            false,
        )
        .await
        .unwrap();
    let placed = copy.run(None, |_| {}).await.unwrap();
    assert_eq!(placed.entry.name, "photo (2).jpg");
    assert_eq!(
        placed.entry.modified.as_deref(),
        Some("2023-11-14T22:13:20Z")
    );

    let copy = service
        .file_copy(
            &ana,
            &order("docs", Some("away"), "", IfExists::Refuse),
            false,
        )
        .await
        .unwrap();
    copy.known_as("op-1");
    assert_eq!(
        kind(service.file_copy_stop(&person("bruno"), "op-1")),
        FilesRefusalKind::NotFound
    );
    service.file_copy_stop(&ana, "op-1").unwrap();
    assert_eq!(
        kind(copy.run(Some("op-1"), |_| {}).await),
        FilesRefusalKind::Failed
    );
    assert!(lab.away.seen().is_empty());
    assert!(service.file_copy_stop(&ana, "op-1").is_err());
}

#[tokio::test]
async fn a_move_to_another_source_keeps_the_original_in_the_trash() {
    let lab = lab();
    let (service, ana) = (&lab.service, person("ana"));
    let moving = service
        .file_copy(
            &ana,
            &order("docs", Some("away"), "", IfExists::Refuse),
            true,
        )
        .await
        .unwrap();
    moving.run(None, |_| {}).await.unwrap();
    assert_eq!(lab.away.file("docs/plan.txt").unwrap(), b"the plan");
    assert!(lab.home.file("docs/plan.txt").is_none());
    let trash = service
        .file_trash_list(&ana, "home", 0, None)
        .await
        .unwrap();
    assert_eq!(trash.trashed[0].entry.path.as_str(), "docs");
}

#[tokio::test]
async fn recent_files_are_ones_own_and_still_there() {
    let lab = lab();
    let (service, ana) = (&lab.service, person("ana"));
    for _ in 0..3 {
        drop(service.file_open(&ana, "home", "photo.jpg").await.unwrap());
    }
    service
        .file_rename(&ana, "home", "docs/plan.txt", "goal.txt", IfExists::Refuse)
        .await
        .unwrap();
    service
        .file_new_folder(&anas_program(), "home", "docs/made")
        .await
        .unwrap();
    // A program reading for her is not her opening it.
    drop(
        service
            .file_open(&anas_program(), "home", "docs/old/notes.txt")
            .await
            .unwrap(),
    );
    let recent = service.file_recent(&ana, None).await.unwrap();
    let told: Vec<_> = recent
        .recent
        .iter()
        .map(|one| (one.entry.path.as_str(), one.act, one.program.as_deref()))
        .collect();
    assert_eq!(
        told,
        [
            ("docs/made", RecentAct::Made, Some("helper")),
            ("docs/goal.txt", RecentAct::Renamed, None),
            ("photo.jpg", RecentAct::Opened, None),
        ]
    );
    service.file_trash(&ana, "home", "photo.jpg").await.unwrap();
    let recent = service.file_recent(&ana, Some(1)).await.unwrap();
    assert_eq!(recent.recent.len(), 1);
    assert_eq!(
        service.file_recent(&ana, None).await.unwrap().recent.len(),
        2
    );
    let brunos = service.file_recent(&person("bruno"), None).await.unwrap();
    assert!(brunos.recent.is_empty());
    assert!(service.file_recent(&Asker::nobody(), None).await.is_err());
}

#[tokio::test]
async fn a_small_picture_is_made_of_a_picture_and_of_nothing_else() {
    let mut large = Vec::new();
    image::DynamicImage::new_rgb8(1200, 600)
        .write_to(
            &mut std::io::Cursor::new(&mut large),
            image::ImageFormat::Png,
        )
        .unwrap();
    let lab = lab_on(Disk::with(&[
        ("large.png", &large),
        ("lies.png", b"<html></html>"),
        ("broken.png", &large[..200]),
    ]));
    let (service, carla) = (&lab.service, person("carla"));
    let small = service
        .file_thumb(&carla, "home", "large.png", Some(300))
        .await
        .unwrap();
    assert_eq!(small.content_type, "image/jpeg");
    let opened = image::load_from_memory(&small.bytes).unwrap();
    assert_eq!((opened.width(), opened.height()), (320, 160));
    let again = service
        .file_thumb(&carla, "home", "large.png", Some(320))
        .await
        .unwrap();
    assert!(Arc::ptr_eq(&small.bytes, &again.bytes), "made twice");
    for other in ["lies.png", "broken.png"] {
        assert_eq!(
            kind(service.file_thumb(&carla, "home", other, None).await),
            FilesRefusalKind::NoPicture
        );
    }
    assert_eq!(
        kind(service.file_thumb(&carla, "away", "large.png", None).await),
        FilesRefusalKind::NotFound
    );
}

#[tokio::test]
async fn the_catalog_lists_and_runs_what_the_caller_may() {
    use crate::actions::Called;
    use paapeos_core::api::actions::{CallRequest, OperationState};
    let lab = lab();
    let listed = |asker: Asker| {
        let service = &lab.service;
        async move {
            let specs = service.catalog_for(&asker).await;
            specs
                .into_iter()
                .map(|spec| spec.id)
                .filter(|id| id.starts_with("files_"))
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(listed(person("ana")).await.len(), 12);
    assert!(listed(person("carla")).await.is_empty());
    let helpers = listed(anas_program()).await;
    assert!(helpers.contains(&"files_new_folder".to_string()));
    assert!(!helpers.contains(&"files_erase".to_string()));

    let call = |id: &'static str, arguments: serde_json::Value| {
        let service = &lab.service;
        async move {
            let request = CallRequest {
                arguments: arguments.as_object().unwrap().clone(),
                dry_run: false,
            };
            service.call(&person("ana"), id, request, None, "en").await
        }
    };
    let copied = call(
        "files_copy",
        serde_json::json!({ "source": "home", "path": "docs", "to_source": "away" }),
    )
    .await
    .unwrap();
    let Called::Ran(answer) = copied else {
        panic!("a dry run")
    };
    assert_eq!(answer.operation.state, OperationState::Succeeded);
    assert_eq!(answer.operation.result.unwrap()["entry"]["path"], "docs");
    let taken = call(
        "files_rename",
        serde_json::json!({ "source": "home", "path": "docs/old", "name": "plan.txt" }),
    )
    .await
    .unwrap_err();
    assert_eq!(taken.body.needs.as_deref(), Some("if_exists"));
    let part = call(
        "files_upload_part",
        serde_json::json!({ "source": "home", "upload": new_id(), "offset": 0, "data": "?" }),
    )
    .await
    .unwrap_err();
    assert_eq!(part.body.needs.as_deref(), Some("data"));
}
