//! A person's folders are theirs and their sharers': an operator, a program
//! without a grant, a machine and nobody read none, and someone else's
//! reads exactly as one that does not exist.

use super::*;
use paapeos_core::credentials::ActorKind;
use paapeos_core::files::{Chunk, Entry, FileLibrary, Holder, Listing, View};
use paapeos_core::model::{Principal, Role};
use paapeos_core::people::OwnGrant;
use paapeos_core::ports::Providers;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

/// A source held in memory: files by path; folders are what they imply.
#[derive(Default)]
struct Memory {
    files: BTreeMap<String, Vec<u8>>,
    down: AtomicBool,
    /// The size a read reports grows by this much each time (a file being
    /// written).
    growing: bool,
    /// Past the first piece, the file reads as written again, same size.
    rewritten: bool,
}

impl Memory {
    fn with(files: &[(&str, &[u8])]) -> Memory {
        Memory {
            files: files
                .iter()
                .map(|(path, bytes)| ((*path).to_string(), bytes.to_vec()))
                .collect(),
            ..Memory::default()
        }
    }

    fn check(&self) -> ProviderResult<()> {
        if self.down.load(Ordering::SeqCst) {
            return Err(ProviderError::Unreachable("memory: down".into()));
        }
        Ok(())
    }

    fn is_folder(&self, path: &RelPath) -> bool {
        path.is_root()
            || self
                .files
                .keys()
                .any(|file| file.starts_with(&format!("{path}/")))
    }
}

#[paapeos_core::async_trait]
impl FileLibrary for Memory {
    async fn item(&self, path: &RelPath) -> ProviderResult<Entry> {
        self.check()?;
        if let Some(bytes) = self.files.get(path.as_str()) {
            return Ok(Entry::file(
                path.clone(),
                bytes.len() as u64,
                Some("2026-12-17T10:00:00Z".into()),
            ));
        }
        if self.is_folder(path) {
            return Ok(Entry::folder(path.clone(), None));
        }
        Err(ProviderError::NotFound("memory: no such entry".into()))
    }

    async fn view(&self, path: &RelPath, view: &View) -> ProviderResult<Listing> {
        self.check()?;
        if !self.is_folder(path) {
            return Err(ProviderError::NotFound("memory: no such folder".into()));
        }
        let prefix = if path.is_root() {
            String::new()
        } else {
            format!("{path}/")
        };
        let mut names = std::collections::BTreeSet::new();
        for file in self.files.keys() {
            if let Some(rest) = file.strip_prefix(&prefix) {
                names.insert(rest.split('/').next().unwrap_or_default().to_string());
            }
        }
        let mut entries = Vec::new();
        for name in names {
            let child = path.join(&name).unwrap();
            entries.push(self.item(&child).await?);
        }
        Ok(Listing::view(entries, view, false))
    }

    async fn read(&self, path: &RelPath, offset: u64, length: usize) -> ProviderResult<Chunk> {
        self.check()?;
        let bytes = self
            .files
            .get(path.as_str())
            .ok_or_else(|| ProviderError::NotFound("memory: no such file".into()))?;
        let start = usize::try_from(offset).unwrap().min(bytes.len());
        let end = (start + length.min(CHUNK_MAX)).min(bytes.len());
        let size = bytes.len() as u64 + if self.growing && offset > 0 { 1 } else { 0 };
        let modified = if self.rewritten && offset > 0 {
            "2026-12-17T10:00:01Z"
        } else {
            "2026-12-17T10:00:00Z"
        };
        Ok(Chunk {
            bytes: bytes[start..end].to_vec(),
            size,
            modified: Some(modified.into()),
        })
    }
}

fn source(service: &str, holder: Holder, library: Memory) -> FileSource {
    FileSource {
        service: service.into(),
        name: service.to_uppercase(),
        holder,
        library: Arc::new(library),
        writing: None,
    }
}

fn service_with(sources: Vec<FileSource>) -> Service {
    Service::new(
        Providers {
            files: sources,
            ..Providers::default()
        },
        Vec::new(),
        Duration::from_secs(2),
    )
}

fn service() -> Service {
    service_with(vec![
        source(
            "ana-files",
            Holder::Person("ana".into()),
            Memory::with(&[
                ("docs/notes.txt", b"hello"),
                ("docs/page.html", b"<html><script>x</script>"),
                ("docs/Report final.pdf", b"%PDF-1.4"),
                ("photos/beach.jpg", b"\xFF\xD8\xFF\xE0"),
            ]),
        ),
        source(
            "bruno-files",
            Holder::Person("bruno".into()),
            Memory::with(&[("secret/plan.txt", b"bruno's")]),
        ),
        source(
            "family",
            Holder::Shared(vec!["ana".into(), "bruno".into()]),
            Memory::with(&[("recipes/notes on bread.txt", b"flour")]),
        ),
    ])
}

fn who(name: &str, role: Role) -> Asker {
    Asker::person(Principal {
        name: name.into(),
        role,
    })
}

fn program(grant: Option<OwnGrant>) -> Asker {
    Asker::program(
        Principal {
            name: "ana".into(),
            role: Role::Viewer,
        },
        ActorKind::Agent,
        grant,
    )
}

#[tokio::test]
async fn each_person_sees_their_own_then_the_shared_and_no_one_elses() {
    let service = service();
    for role in [Role::Member, Role::Viewer, Role::Operator] {
        let view = service.files(&who("ana", role)).await;
        let roots: Vec<(&str, bool)> = view
            .roots
            .iter()
            .map(|root| (root.service.as_str(), root.shared))
            .collect();
        assert_eq!(roots, [("ana-files", false), ("family", true)]);
        assert!(view.roots.iter().all(|root| root.top.ready().is_some()));
        let text = serde_json::to_string(&view).unwrap();
        assert!(!text.contains("bruno"), "{text}");
    }
}

#[tokio::test]
async fn an_operator_a_program_without_a_grant_a_machine_and_nobody_read_none() {
    let service = service();
    let ungranted = program(None);
    let other_grant = program(Some(OwnGrant {
        person: "ana".into(),
        reads: vec![Own::Photos],
    }));
    for caller in [
        who("root", Role::Operator),
        who("ana", Role::Machine),
        Asker::nobody(),
        ungranted,
        other_grant,
    ] {
        let view = service.files(&caller).await;
        assert!(view.roots.is_empty(), "{caller:?}");
        assert!(view.configured);
        for (source, path) in [
            ("ana-files", "docs"),
            ("bruno-files", "secret"),
            ("family", ""),
        ] {
            assert_eq!(
                service.file_folder(&caller, source, path, 0, None).await,
                Err(FilesRefusal::not_found()),
                "{caller:?} {source}"
            );
        }
        assert!(service
            .file_search(&caller, "notes")
            .await
            .unwrap()
            .found
            .is_empty());
        assert!(service
            .file_open(&caller, "ana-files", "docs/notes.txt")
            .await
            .is_err());
    }
}

#[tokio::test]
async fn someone_elses_folder_reads_as_one_that_does_not_exist() {
    let service = service();
    let ana = who("ana", Role::Operator);
    let theirs = service
        .file_folder(&ana, "bruno-files", "secret", 0, None)
        .await;
    let nothing = service.file_folder(&ana, "nowhere", "", 0, None).await;
    let missing = service
        .file_folder(&ana, "ana-files", "nothing", 0, None)
        .await;
    assert_eq!(theirs, nothing);
    assert_eq!(theirs, missing);
    assert_eq!(
        service
            .file_item(&ana, "bruno-files", "secret/plan.txt")
            .await,
        Err(FilesRefusal::not_found())
    );
}

#[tokio::test]
async fn a_program_reads_with_its_persons_grant_of_files() {
    let service = service();
    let granted = program(Some(OwnGrant {
        person: "ana".into(),
        reads: vec![Own::Files],
    }));
    let view = service.files(&granted).await;
    assert_eq!(view.roots.len(), 2);
    let read = service
        .file_text(&granted, "ana-files", "docs/notes.txt", 0, 1024)
        .await
        .unwrap();
    assert_eq!((read.text.as_str(), read.cut), ("hello", false));
    assert_eq!(
        service
            .file_text(&granted, "bruno-files", "secret/plan.txt", 0, 1024)
            .await
            .unwrap_err()
            .kind,
        FilesRefusalKind::NotFound
    );
}

#[tokio::test]
async fn paths_are_checked_and_content_is_typed_by_its_bytes() {
    let service = service();
    let ana = who("ana", Role::Member);
    for hostile in ["../bruno-files", "/etc", "docs/../..", "a\\b", "CON"] {
        let refused = service
            .file_folder(&ana, "ana-files", hostile, 0, None)
            .await;
        assert_eq!(
            refused.unwrap_err().kind,
            FilesRefusalKind::Invalid,
            "{hostile}"
        );
    }
    let page = service
        .file_item(&ana, "ana-files", "docs/page.html")
        .await
        .unwrap();
    let content = page.content.unwrap();
    assert!(!content.inline);
    assert_eq!(content.content_type, files::DOWNLOAD_TYPE);
    let photo = service
        .file_item(&ana, "ana-files", "photos/beach.jpg")
        .await
        .unwrap();
    assert_eq!(photo.content.unwrap().content_type, "image/jpeg");
    assert!(service
        .file_item(&ana, "ana-files", "docs")
        .await
        .unwrap()
        .content
        .is_none());
    // Text only, for MCP.
    assert_eq!(
        service
            .file_text(&ana, "ana-files", "docs/page.html", 0, 100)
            .await
            .unwrap_err()
            .kind,
        FilesRefusalKind::Invalid
    );
    let first = service
        .file_text(&ana, "ana-files", "docs/notes.txt", 0, 3)
        .await
        .unwrap();
    assert_eq!((first.text.as_str(), first.next), ("hel", Some(3)));
    let rest = service
        .file_text(&ana, "ana-files", "docs/notes.txt", 3, 100)
        .await
        .unwrap();
    assert_eq!((rest.text.as_str(), rest.next), ("lo", None));
}

#[tokio::test]
async fn a_search_finds_names_in_every_root_of_the_caller_only() {
    let service = service();
    let ana = who("ana", Role::Member);
    let found = service.file_search(&ana, "NOTES").await.unwrap();
    let paths: Vec<(&str, &str)> = found
        .found
        .iter()
        .map(|f| (f.service.as_str(), f.entry.path.as_str()))
        .collect();
    assert_eq!(
        paths,
        [
            ("ana-files", "docs/notes.txt"),
            ("family", "recipes/notes on bread.txt")
        ]
    );
    assert!(found.complete);
    // Typed with accents or without: the name has the ones it has.
    let accents = service.file_search(&ana, "n\u{f3}tes").await.unwrap();
    assert_eq!(accents.found.len(), 2);
    let bruno = service.file_search(&ana, "plan").await.unwrap();
    assert!(bruno.found.is_empty());
    assert!(service.file_search(&ana, "  ").await.is_err());
}

#[tokio::test]
async fn a_source_that_is_down_did_not_answer_it_is_never_empty() {
    let memory = Memory::with(&[("a.txt", b"a")]);
    memory.down.store(true, Ordering::SeqCst);
    let service = service_with(vec![source(
        "ana-files",
        Holder::Person("ana".into()),
        memory,
    )]);
    let ana = who("ana", Role::Member);
    let view = service.files(&ana).await;
    assert!(matches!(view.roots[0].top, Section::Failed(_)));
    let refused = service.file_folder(&ana, "ana-files", "", 0, None).await;
    assert_eq!(refused.unwrap_err().kind, FilesRefusalKind::Failed);
    let search = service.file_search(&ana, "a").await.unwrap();
    assert!(!search.complete);
    assert_eq!(search.failed, ["ana-files"]);
}

#[tokio::test]
async fn reads_are_limited_and_a_file_that_changes_is_not_served_whole() {
    let service = service();
    let ana = who("ana", Role::Member);
    let mut open = Vec::new();
    for _ in 0..READS_PER_PERSON {
        open.push(
            service
                .file_open(&ana, "ana-files", "docs/notes.txt")
                .await
                .unwrap(),
        );
    }
    let refused = service.file_open(&ana, "ana-files", "docs/notes.txt").await;
    assert_eq!(refused.unwrap_err().kind, FilesRefusalKind::TooMany);
    drop(open.pop());
    let file = service
        .file_open(&ana, "ana-files", "docs/notes.txt")
        .await
        .unwrap();
    assert_eq!(file.chunk(0, 1 << 30).await.unwrap(), b"hello");
    assert_eq!(file.chunk(1, 2).await.unwrap(), b"el");

    let growing = Memory {
        growing: true,
        ..Memory::with(&[("log.txt", b"line one\n")])
    };
    let service = service_with(vec![source(
        "ana-files",
        Holder::Person("ana".into()),
        growing,
    )]);
    let file = service
        .file_open(&ana, "ana-files", "log.txt")
        .await
        .unwrap();
    assert_eq!(
        file.chunk(4, 4).await.unwrap_err().kind,
        FilesRefusalKind::Failed
    );
}

#[tokio::test]
async fn pages_are_bounded() {
    let names: Vec<String> = (0..300).map(|i| format!("many/f{i:03}")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
    let service = service_with(vec![source(
        "ana-files",
        Holder::Person("ana".into()),
        Memory::with(&files),
    )]);
    let ana = who("ana", Role::Member);
    let first = service
        .file_folder(&ana, "ana-files", "many", 0, Some(10_000))
        .await
        .unwrap();
    assert_eq!(first.listing.entries.len(), PAGE_MAX);
    assert_eq!(first.next(), Some(PAGE_MAX));
    let second = service
        .file_folder(&ana, "ana-files", "many", PAGE_MAX, None)
        .await
        .unwrap();
    assert_eq!(second.listing.entries.len(), 100);
    assert_eq!(second.next(), None);
}

#[tokio::test]
async fn one_person_holds_a_few_places_and_the_server_a_few_more() {
    let service = service();
    let ana = who("ana", Role::Member);
    let bruno = who("bruno", Role::Member);
    let mut held = Vec::new();
    for _ in 0..READS_PER_PERSON {
        held.push(
            service
                .file_open(&ana, "ana-files", "docs/notes.txt")
                .await
                .unwrap(),
        );
    }
    // Ana's downloads that nobody takes do not stop Bruno.
    let more = service.file_open(&ana, "ana-files", "docs/notes.txt").await;
    assert_eq!(more.unwrap_err().kind, FilesRefusalKind::TooMany);
    let search = service.file_search(&ana, "notes").await;
    assert_eq!(
        search.unwrap_err().kind,
        FilesRefusalKind::TooMany,
        "a search takes a place"
    );
    assert!(service
        .file_open(&bruno, "family", "recipes/notes on bread.txt")
        .await
        .is_ok());
    assert!(service.file_search(&bruno, "bread").await.is_ok());

    // The server's own limit holds for many people.
    let people: Vec<String> = (0..10).map(|i| format!("p{i}")).collect();
    let shared = service_with(vec![source(
        "family",
        Holder::Shared(people.clone()),
        Memory::with(&[("a.txt", b"a")]),
    )]);
    let mut opened = Vec::new();
    let mut refused = 0;
    for person in &people {
        match shared
            .file_open(&who(person, Role::Member), "family", "a.txt")
            .await
        {
            Ok(file) => opened.push(file),
            Err(_) => refused += 1,
        }
    }
    assert_eq!(opened.len(), READS_MAX);
    assert_eq!(refused, people.len() - READS_MAX);
}

#[tokio::test(start_paused = true)]
async fn a_read_nobody_takes_gives_its_place_up() {
    let service = service();
    let ana = who("ana", Role::Member);
    let mut held = Vec::new();
    for _ in 0..READS_PER_PERSON {
        held.push(
            service
                .file_open(&ana, "ana-files", "docs/notes.txt")
                .await
                .unwrap(),
        );
    }
    assert!(service
        .file_open(&ana, "ana-files", "docs/notes.txt")
        .await
        .is_err());
    tokio::time::sleep(Duration::from_secs(READ_IDLE_SECONDS * 2)).await;
    // Their places are free again, and the stale reads say so.
    let fresh = service
        .file_open(&ana, "ana-files", "docs/notes.txt")
        .await
        .unwrap();
    assert_eq!(fresh.chunk(0, 5).await.unwrap(), b"hello");
    let stale = held[0].chunk(0, 5).await;
    assert_eq!(stale.unwrap_err().kind, FilesRefusalKind::Failed);
}

#[tokio::test]
async fn a_file_written_again_with_the_same_size_is_not_served_mixed() {
    let rewritten = Memory {
        rewritten: true,
        ..Memory::with(&[("doc.txt", b"version one\n")])
    };
    let service = service_with(vec![source(
        "ana-files",
        Holder::Person("ana".into()),
        rewritten,
    )]);
    let file = service
        .file_open(&who("ana", Role::Member), "ana-files", "doc.txt")
        .await
        .unwrap();
    assert_eq!(file.chunk(0, 4).await.unwrap(), b"vers");
    assert_eq!(
        file.chunk(4, 4).await.unwrap_err().kind,
        FilesRefusalKind::Failed
    );
}
