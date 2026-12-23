use super::*;
use crate::events::{Bus, Notifier};
use crate::{ActionLimit, Providers};
use paapeos_core::model::Role;
use paapeos_core::people::Asker;
use paapeos_core::ports::{AuditLog, NotificationStore, ProviderResult, SystemClock};
use paapeos_core::presentation::i18n::I18n;
use paapeos_core::roster::Roster;
use paapeos_core::settings::SettingsPart;
use paapeos_store::MemoryStore;
use std::sync::{Arc, RwLock};

const DAY: u64 = 24 * 60 * 60 * 1000;
const NOW: u64 = 1_800_000_000_000;

struct Lab {
    service: Service,
    store: Arc<MemoryStore>,
    i18n: I18n,
    ana: Asker,
    vic: Asker,
    bo: Asker,
}

fn person(name: &str, role: Role) -> Asker {
    Asker::person(Principal {
        name: name.to_string(),
        role,
    })
}

async fn lab(burst: u32) -> Lab {
    let store = Arc::new(MemoryStore::default());
    let bus = Arc::new(
        Bus::new(store.clone(), Arc::new(SystemClock), 100, 4)
            .await
            .unwrap(),
    );
    let roster = Roster::of_tokens([
        ("ana".to_string(), Role::Operator),
        ("vic".to_string(), Role::Viewer),
        ("bo".to_string(), Role::Member),
    ]);
    let notifier =
        Notifier::new(bus, store.clone(), None).with_roster(Arc::new(RwLock::new(roster)));
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_state(store.clone())
        .with_audit(store.clone())
        .with_notifier(Arc::new(notifier))
        .with_action_limit(ActionLimit {
            burst,
            window: Duration::from_secs(600),
        });
    Lab {
        service,
        store,
        i18n: I18n::load().unwrap(),
        ana: person("ana", Role::Operator),
        vic: person("vic", Role::Viewer),
        bo: person("bo", Role::Member),
    }
}

impl Lab {
    fn tx<'a>(&'a self, asker: &'a Asker) -> Texts<'a> {
        Texts {
            i18n: &self.i18n,
            lang: Lang::En,
            site: "Lab",
            adapters: &[],
            caller: asker.principal(),
            asker,
        }
    }

    async fn send(&self, report: Report, at: u64) -> Result<Received, ReportError> {
        self.service.report_at(&self.tx(&self.bo), report, at).await
    }

    async fn groups(&self, now: u64) -> Vec<ReportGroup> {
        self.service
            .reports_at(&self.tx(&self.ana), now)
            .await
            .unwrap()
    }

    async fn told(&self, who: &str) -> usize {
        self.store
            .notifications(who, false, 100)
            .await
            .unwrap()
            .len()
    }
}

fn report(client: Client, place: &str) -> Report {
    Report {
        client,
        version: "0.14.0".to_string(),
        system: "Android 14".to_string(),
        place: place.to_string(),
        code: "P-SVC-502".to_string(),
        at: "2027-01-15T08:00:00Z".to_string(),
        steps: vec!["home".to_string(), place.to_string()],
        note: None,
        ended: None,
    }
}

#[tokio::test]
async fn reports_of_one_failure_are_counted_together_and_told_once() {
    let lab = lab(100).await;
    let first = lab.send(report(Client::Phone, "media"), NOW).await.unwrap();
    assert_eq!(first.key, "P-SVC-502@media");
    assert!(first.id.starts_with("r_"));
    let groups = lab.groups(NOW).await;
    assert_eq!(groups.len(), 1);
    assert_eq!((groups[0].code.as_str(), groups[0].count), ("P-SVC-502", 1));

    let mut desktop = report(Client::Desktop, "media");
    desktop.system = "Windows 11".to_string();
    desktop.note = Some("it stopped twice".to_string());
    desktop.ended = Some("paapeos-desktop/src/app.rs:120".to_string());
    let second = lab.send(desktop, NOW + 1000).await.unwrap();
    assert_eq!(second.key, first.key);
    lab.send(report(Client::Phone, "games"), NOW - 1000)
        .await
        .unwrap();

    let groups = lab.groups(NOW + 2000).await;
    let keys: Vec<&str> = groups.iter().map(|group| group.key.as_str()).collect();
    assert_eq!(keys, ["P-SVC-502@media", "P-SVC-502@games"], "newest first");
    let media = &groups[0];
    assert_eq!(media.count, 2);
    assert_eq!(media.client, Client::Desktop);
    assert_eq!(media.systems, ["Android 14", "Windows 11"]);
    assert_eq!(media.ended, ["paapeos-desktop/src/app.rs:120"]);
    assert!(media.issue.contains("app%2Ers%3A120"), "{}", media.issue);
    assert_eq!(media.versions, ["0.14.0"]);
    assert_eq!(media.notes, ["it stopped twice"]);
    assert_eq!(media.first, time::rfc3339(NOW / 1000));
    assert_eq!(media.last, time::rfc3339(NOW / 1000 + 1));
    assert!(!media.solved);
    // Two keys, so two notices, and only to the operator.
    assert_eq!(lab.told("ana").await, 2);
    assert_eq!(lab.told("vic").await + lab.told("bo").await, 0);

    // The issue is an address of the project, with the facts and no note.
    assert!(media
        .issue
        .starts_with(concat!(env!("CARGO_PKG_REPOSITORY"), "/issues/new?title=")));
    assert!(media.issue.contains("title=P%2DSVC%2D502%3A%20A%20service"));
    assert!(media.issue.contains("Reports%3A%202"));
    assert!(!media.issue.contains("twice"));
    assert!(!media.issue.contains(' '));
}

#[tokio::test]
async fn reports_keep_no_token_address_or_title() {
    let lab = lab(100).await;
    let mut dirty = report(Client::Phone, "media");
    dirty.version = "Bearer swordfish".to_string();
    dirty.system = "Android at 192.0.2.7".to_string();
    dirty.at = "https://media.example.org".to_string();
    dirty.steps = vec!["A Great Film".to_string(), "media".to_string()];
    dirty.note = Some("\"A Great Film\" token=swordfish nas.homelab.example".to_string());
    lab.send(dirty, NOW).await.unwrap();

    let mut kept = serde_json::to_string(&lab.groups(NOW).await).unwrap();
    for key in lab.store.keys(REPORTS).await.unwrap() {
        let value = lab.store.get(&key).await.unwrap().unwrap();
        kept.push_str(&String::from_utf8(value).unwrap());
    }
    for trace in [
        "swordfish",
        "192.0.2.7",
        "media.example.org",
        "homelab.example",
        "Great",
        "Film",
    ] {
        assert!(!kept.contains(trace), "{trace}: {kept}");
    }
    assert!(!kept.contains("\"bo\""), "no name is kept: {kept}");

    // A code or a place that is none becomes no key of the store.
    for (code, place) in [("P-SVC-502", "A Great Film"), ("../x", "media")] {
        let mut wrong = report(Client::Phone, place);
        wrong.code = code.to_string();
        assert!(matches!(
            lab.send(wrong, NOW).await,
            Err(ReportError::Invalid(_))
        ));
    }
    assert_eq!(lab.store.keys(REPORTS).await.unwrap().len(), 1);
}

#[tokio::test]
async fn reports_over_the_bounds_or_the_limit_are_refused() {
    let lab = lab(100).await;
    let mut steps = report(Client::Phone, "media");
    steps.steps = vec!["home".to_string(); STEPS_MAX + 1];
    let mut note = report(Client::Phone, "media");
    note.note = Some("é".repeat(NOTE_MAX + 1));
    let mut field = report(Client::Phone, "media");
    field.system = "x ".repeat(101);
    for too_large in [steps, note, field] {
        assert!(matches!(
            lab.send(too_large, NOW).await,
            Err(ReportError::Invalid(_))
        ));
    }
    assert!(lab.store.keys(REPORTS).await.unwrap().is_empty());

    let lab = self::lab(2).await;
    for _ in 0..2 {
        lab.send(report(Client::Phone, "media"), NOW).await.unwrap();
    }
    assert!(matches!(
        lab.send(report(Client::Phone, "media"), NOW).await,
        Err(ReportError::TooMany { .. })
    ));
}

#[tokio::test]
async fn reports_past_the_number_kept_drop_the_oldest() {
    let lab = lab(1000).await;
    lab.send(report(Client::Phone, "oldest"), NOW)
        .await
        .unwrap();
    for n in 1..REPORTS_MAX as u64 {
        lab.send(report(Client::Phone, "media"), NOW + n)
            .await
            .unwrap();
    }
    assert_eq!(lab.groups(NOW + DAY).await.len(), 2);
    lab.send(report(Client::Phone, "media"), NOW + DAY)
        .await
        .unwrap();
    assert_eq!(lab.store.keys(REPORTS).await.unwrap().len(), REPORTS_MAX);
    let groups = lab.groups(NOW + DAY).await;
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].count, REPORTS_MAX);
}

#[tokio::test]
async fn reports_older_than_thirty_days_are_gone() {
    let lab = lab(100).await;
    lab.send(report(Client::Phone, "games"), NOW).await.unwrap();
    lab.service
        .solve_report(lab.ana.principal().unwrap(), "P-SVC-502@games")
        .await
        .unwrap();
    // Not shown once too old, even before anything else is stored.
    assert!(lab.groups(NOW + 30 * DAY + 1).await.is_empty());
    assert_eq!(lab.groups(NOW + 30 * DAY).await.len(), 1);
    lab.send(report(Client::Phone, "media"), NOW + 30 * DAY + 1)
        .await
        .unwrap();
    assert_eq!(lab.store.keys(REPORTS).await.unwrap().len(), 1);
    assert!(
        lab.store.keys(SOLVED).await.unwrap().is_empty(),
        "the mark goes with the reports"
    );
}

#[tokio::test]
async fn reports_are_solved_by_an_operator_alone_and_open_again() {
    let lab = lab(100).await;
    let key = lab
        .send(report(Client::Phone, "media"), NOW)
        .await
        .unwrap()
        .key;
    for other in [&lab.vic, &lab.bo] {
        assert_eq!(
            lab.service.reports_at(&lab.tx(other), NOW).await,
            Err(ReportError::Forbidden)
        );
        assert_eq!(
            lab.service
                .solve_report(other.principal().unwrap(), &key)
                .await,
            Err(ReportError::Forbidden)
        );
    }
    let ana = lab.ana.principal().unwrap();
    assert_eq!(
        lab.service.solve_report(ana, "P-SVC-502@nowhere").await,
        Err(ReportError::NotFound)
    );
    lab.service.solve_report(ana, &key).await.unwrap();
    assert!(lab.groups(NOW).await[0].solved);

    let audited: Vec<(String, String, &str)> = lab
        .store
        .recent(10)
        .await
        .unwrap()
        .iter()
        .map(|event| {
            assert_eq!(event.action, SOLVE_ACTION);
            (
                event.actor.clone(),
                event.target.clone(),
                event.outcome.slug(),
            )
        })
        .rev()
        .collect();
    let audit = |who: &str, outcome| (who.to_string(), key.clone(), outcome);
    assert_eq!(
        audited,
        [
            audit("vic", "refused"),
            audit("bo", "refused"),
            audit("ana", "requested"),
            audit("ana", "succeeded"),
        ]
    );

    // A newer report of the same failure opens it again, and tells nobody.
    lab.send(report(Client::Phone, "media"), NOW + 1)
        .await
        .unwrap();
    let groups = lab.groups(NOW + 1).await;
    assert!(!groups[0].solved);
    assert_eq!(groups[0].count, 2);
    assert_eq!(lab.told("ana").await, 1);
}

/// A state that cannot be read.
struct Broken;

fn broken<T>() -> ProviderResult<T> {
    Err(ProviderError::Unreachable("the disk failed".to_string()))
}

#[paapeos_core::async_trait]
impl StateStore for Broken {
    async fn get(&self, _: &str) -> ProviderResult<Option<Vec<u8>>> {
        broken()
    }
    async fn put(&self, _: &str, _: Vec<u8>) -> ProviderResult<()> {
        broken()
    }
    async fn delete(&self, _: &str) -> ProviderResult<()> {
        broken()
    }
    async fn keys(&self, _: &str) -> ProviderResult<Vec<String>> {
        broken()
    }
}

#[tokio::test]
async fn reports_that_cannot_be_read_are_not_said_to_be_none() {
    let mut lab = lab(100).await;
    for (store, status, said) in [
        (None, 200, "This server keeps no reports."),
        (
            Some(Arc::new(Broken) as Arc<dyn StateStore>),
            503,
            "the disk failed",
        ),
    ] {
        lab.service.state_store = store;
        let (answered, screen) = lab
            .service
            .settings_screen(&lab.tx(&lab.ana), Some(SettingsPart::Reports), None)
            .await;
        let screen = serde_json::to_string(&screen).unwrap();
        assert_eq!(answered, status, "{screen}");
        assert!(screen.contains(said), "{screen}");
    }
}
