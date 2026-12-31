use super::*;
use paapeos_core::async_trait;
use paapeos_core::model::Role;
use paapeos_core::packages::{Contents, Deletion, Held, Lists, Page, Part, PartRole, Way};
use paapeos_core::ports::{AuditLog, ProviderError, Providers};
use paapeos_store::MemoryStore;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

/// A repository of one tag and one package, which can stop answering. It
/// counts how often it is asked what each is made of.
#[derive(Default)]
struct Shelf {
    silent: AtomicBool,
    images: AtomicUsize,
    files: AtomicUsize,
}

#[async_trait]
impl PackageRepository for Shelf {
    fn address(&self) -> String {
        "https://images.example.org".into()
    }

    async fn offers(&self) -> ProviderResult<Vec<Offer>> {
        if self.silent.load(Ordering::SeqCst) {
            return Err(ProviderError::Unreachable(
                "shelf: connection failed".into(),
            ));
        }
        let offer = |kind| Offer {
            kind,
            lists: Lists::All,
            takes: false,
            resumes: false,
            deletion: Deletion::None,
        };
        Ok(vec![offer(PackageKind::Image), offer(PackageKind::Deb)])
    }

    async fn list(&self, kind: PackageKind, _: Option<&str>) -> ProviderResult<Page> {
        let package = match kind {
            PackageKind::Image => "image:nas/lab/site@1",
            _ => "deb:nas/tool@1",
        };
        let held = Held {
            package: package.parse().unwrap(),
            sent_at: Some("2026-01-02T03:04:05Z".into()),
            sent_by: None,
            url: None,
        };
        // A place that repeats itself is not read for ever.
        Ok(Page {
            held: vec![held],
            next: (kind == PackageKind::Deb).then(|| "again".into()),
            left_out: 0,
        })
    }

    async fn contents(&self, package: &PackageRef) -> ProviderResult<Contents> {
        let (count, role, digit) = match package.kind() {
            PackageKind::Image => (&self.images, PartRole::Root, "1"),
            _ => (&self.files, PartRole::File, "2"),
        };
        count.fetch_add(1, Ordering::SeqCst);
        Ok(Contents {
            parts: vec![Part {
                role,
                sum: Some(format!("sha256:{}", digit.repeat(64)).parse().unwrap()),
                size: Some(10),
                media_type: None,
                file: None,
            }],
            platforms: vec![],
        })
    }

    async fn ways(&self, _: PackageKind, _: Option<&PackageRef>) -> ProviderResult<Vec<Way>> {
        Ok(vec![Way {
            system: "Any".into(),
            steps: vec![],
        }])
    }
}

fn service(shelf: &Arc<Shelf>) -> Service {
    let providers = Providers {
        packages: vec![Source::new(
            "nas",
            "NAS",
            shelf.clone() as Arc<dyn PackageRepository>,
        )],
        ..Providers::default()
    };
    Service::new(providers, vec![], Duration::from_secs(5))
        .with_state(Arc::new(MemoryStore::default()))
}

#[tokio::test]
async fn what_was_read_stays_when_the_place_stops_answering() {
    let shelf = Arc::new(Shelf::default());
    let service = service(&shelf);
    let empty = service.packages().await;
    assert_eq!(
        (empty.repositories.len(), empty.repositories[0].read),
        (1, None)
    );

    service.read_packages(1_000).await.unwrap();
    let read = service.packages().await;
    let one = &read.repositories[0];
    assert_eq!(
        (one.read, one.room.bytes(), one.packages),
        (Some(1_000), 20, 2)
    );
    assert_eq!(read.largest.len(), 2);

    // Not before its time; then again, and what cannot change is not asked.
    service.read_packages(1_000 + READ_EVERY - 1).await.unwrap();
    assert_eq!(shelf.images.load(Ordering::SeqCst), 1);
    service.read_packages(1_000 + READ_EVERY).await.unwrap();
    assert_eq!(shelf.images.load(Ordering::SeqCst), 2);
    assert_eq!(
        shelf.files.load(Ordering::SeqCst),
        1,
        "what is on two pages is one"
    );

    shelf.silent.store(true, Ordering::SeqCst);
    let later = 1_000 + 2 * READ_EVERY;
    service.read_packages(later).await.unwrap();
    let one = service.packages().await.repositories.remove(0);
    assert_eq!((one.read, one.room.bytes()), (Some(1_000 + READ_EVERY), 20));
    let failure = one.failure.expect("why");
    assert!(failure.message.contains("connection failed"));

    // It is asked again sooner than one that answers.
    shelf.silent.store(false, Ordering::SeqCst);
    service.read_packages(later + ASK_AGAIN).await.unwrap();
    assert_eq!(service.packages().await.repositories[0].failure, None);
}

#[tokio::test]
async fn the_lines_name_what_is_there_and_nothing_else() {
    let service = service(&Arc::new(Shelf::default()));
    service.read_packages(1_000).await.unwrap();
    let kinds = |ways: RepositoryWays| ways.kinds.iter().map(|one| one.kind).collect::<Vec<_>>();
    let all = service.package_ways("nas", None).await.unwrap();
    assert_eq!(kinds(all), [PackageKind::Image, PackageKind::Deb]);
    let one = service.package_ways("nas", Some("image:lab/site")).await;
    assert_eq!(kinds(one.unwrap()), [PackageKind::Image]);
    for gone in ["image:lab/other", "deb:lab/site", "site", "disk:x"] {
        assert!(
            service.package_ways("nas", Some(gone)).await.is_none(),
            "{gone}"
        );
    }
    assert!(service.package_ways("cloud", None).await.is_none());
    assert!(service.package_repository("cloud").await.is_none());
}

#[tokio::test]
async fn only_an_operator_asks_and_each_time_is_recorded() {
    let shelf = Arc::new(Shelf::default());
    let store = Arc::new(MemoryStore::default());
    let service = service(&shelf).with_audit(store.clone());
    let who = |role| Principal {
        name: "ana".into(),
        role,
    };
    for role in [Role::Viewer, Role::Member] {
        let asked = service.ask_packages(&who(role), None, 1_000).await;
        assert_eq!(asked, Err(AskError::Forbidden), "{role:?}");
    }
    assert_eq!(shelf.images.load(Ordering::SeqCst), 0, "nothing was asked");
    let operator = who(Role::Operator);
    let gone = service.ask_packages(&operator, Some("cloud"), 1_000).await;
    assert_eq!(gone, Err(AskError::NotFound));
    let read = service.ask_packages(&operator, Some("nas"), 1_000).await;
    assert_eq!(read, Ok(vec!["nas".to_string()]));
    assert_eq!(service.packages().await.repositories[0].read, Some(1_000));
    let events = store.recent(10).await.unwrap();
    let said: Vec<(&str, bool)> = events
        .iter()
        .map(|one| {
            let refused = matches!(one.outcome, AuditOutcome::Refused(_));
            (one.target.as_str(), refused)
        })
        .collect();
    assert_eq!(said.iter().filter(|one| one.1).count(), 2, "{said:?}");
    let ours = events.iter().filter(|one| one.target == "nas").count();
    assert_eq!(ours, 2, "asked for, and done: {said:?}");
    assert!(events.iter().all(|one| one.action == READ_ACTION));
}
