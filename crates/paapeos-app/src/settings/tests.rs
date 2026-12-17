use super::*;
use crate::audit::{within, AuditContext};
use paapeos_core::model::{AuditVia, Role};
use paapeos_store::MemoryStore;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const FILE: &str = r#"
[server]
default_lang = "es"

[[services]]
id = "films"
adapter = "plex"
url = "http://192.0.2.20:32400"
token_file = "/etc/paapeos/plex.token"
"#;

/// Builds nothing; refuses a merged table whose `server.title` is
/// `"broken"`, and records what was swapped in.
#[derive(Default)]
struct Fake {
    swapped: Arc<Mutex<Vec<toml::Table>>>,
    prepared: AtomicUsize,
    refuse: Mutex<Option<String>>,
}

struct Ready {
    merged: toml::Table,
    swapped: Arc<Mutex<Vec<toml::Table>>>,
}

impl Prepared for Ready {
    fn notes(&self) -> Vec<String> {
        Vec::new()
    }
    fn swap(self: Box<Self>) {
        self.swapped.lock().unwrap().push(self.merged);
    }
}

#[async_trait]
impl Apply for Fake {
    async fn prepare(&self, merged: &toml::Table) -> Result<Box<dyn Prepared>, String> {
        self.prepared.fetch_add(1, Ordering::SeqCst);
        if let Some(why) = self.refuse.lock().unwrap().clone() {
            return Err(why);
        }
        Ok(Box::new(Ready {
            merged: merged.clone(),
            swapped: self.swapped.clone(),
        }))
    }
    async fn probe(&self, merged: &toml::Table, id: &str) -> Result<Probe, String> {
        service_in(merged, id).ok_or("no such service")?;
        Ok(Probe {
            health: Health::Up,
            detail: None,
        })
    }
}

fn operator() -> Principal {
    Principal {
        name: "ops".into(),
        role: Role::Operator,
    }
}

fn setup(policy: Policy) -> (Settings, Arc<MemoryStore>, Arc<Fake>) {
    let store = Arc::new(MemoryStore::default());
    let fake = Arc::new(Fake::default());
    let settings = Settings::new(
        store.clone(),
        store.clone(),
        toml::from_str(FILE).unwrap(),
        policy,
        fake.clone(),
        Version::empty(),
        None,
    );
    (settings, store, fake)
}

fn lang(code: &str) -> Edit {
    Edit::Interface {
        default_lang: Some(code.into()),
        theme: None,
        shell: None,
        sections: BTreeMap::new(),
    }
}

#[tokio::test]
async fn a_save_is_checked_written_applied_and_audited_with_old_and_new() {
    let (settings, store, fake) = setup(Policy::default());
    let saved = settings
        .save(&operator(), 0, lang("pt"), false)
        .await
        .unwrap();
    assert_eq!(saved.version, 1);
    assert_eq!(saved.changes[0].key, "server.default_lang");
    assert_eq!(fake.swapped.lock().unwrap().len(), 1);
    // Kept: a new instance reads it back.
    let loaded = load(store.as_ref()).await.unwrap();
    assert_eq!(loaded.version, 1);
    assert_eq!(loaded.overlay.default_lang.as_deref(), Some("pt"));
    let events = store.recent(10).await.unwrap();
    let change = events
        .iter()
        .find(|e| e.outcome == AuditOutcome::Succeeded)
        .unwrap();
    assert_eq!(change.action, CHANGE_ACTION);
    assert_eq!(change.target, "server.default_lang: \"es\" -> \"pt\"");
    assert!(events.iter().any(|e| e.outcome == AuditOutcome::Requested));
    assert_eq!(settings.history().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_save_on_an_older_version_is_refused_and_nothing_is_written() {
    let (settings, store, fake) = setup(Policy::default());
    settings
        .save(&operator(), 0, lang("pt"), false)
        .await
        .unwrap();
    let late = settings.save(&operator(), 0, lang("en"), false).await;
    assert_eq!(late, Err(SettingsError::Conflict { current: 1 }));
    assert_eq!(load(store.as_ref()).await.unwrap().version, 1);
    assert_eq!(fake.swapped.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn concurrent_saves_on_one_version_let_one_through() {
    let (settings, _store, _fake) = setup(Policy::default());
    let op = operator();
    let (a, b) = tokio::join!(
        settings.save(&op, 0, lang("pt"), false),
        settings.save(&op, 0, lang("en"), false)
    );
    assert!(a.is_ok() != b.is_ok(), "{a:?} {b:?}");
}

#[tokio::test]
async fn a_dry_run_checks_builds_and_tries_but_writes_nothing() {
    let (settings, store, fake) = setup(Policy::default());
    let request = ServiceRequest {
        id: "metrics".into(),
        adapter: Some("prometheus".into()),
        url: Some("http://192.0.2.10:9090".into()),
        ..ServiceRequest::default()
    };
    let tried = settings
        .save(&operator(), 0, Edit::Service(request), true)
        .await
        .unwrap();
    assert!(tried.dry_run);
    assert_eq!(tried.probe.unwrap().health, Health::Up);
    assert_eq!(tried.changes[0].key, "services.metrics");
    assert_eq!(fake.prepared.load(Ordering::SeqCst), 1);
    assert!(fake.swapped.lock().unwrap().is_empty());
    assert_eq!(load(store.as_ref()).await.unwrap().version, 0);
    assert!(
        store.recent(10).await.unwrap().is_empty(),
        "a dry run is not audited"
    );
}

#[tokio::test]
async fn a_result_that_fails_to_build_changes_nothing() {
    let (settings, store, fake) = setup(Policy::default());
    *fake.refuse.lock().unwrap() = Some("services[1].url: unreachable scheme".into());
    let refused = settings.save(&operator(), 0, lang("pt"), false).await;
    assert!(matches!(refused, Err(SettingsError::Invalid(ref why)) if why.contains("services[1]")));
    assert!(fake.swapped.lock().unwrap().is_empty());
    assert_eq!(load(store.as_ref()).await.unwrap().version, 0);
    assert_eq!(settings.current().version, 0);
}

#[tokio::test]
async fn viewers_programs_and_a_closed_policy_are_refused() {
    let (settings, _store, _fake) = setup(Policy::default());
    let viewer = Principal {
        name: "reader".into(),
        role: Role::Viewer,
    };
    assert!(matches!(
        settings.save(&viewer, 0, lang("pt"), false).await,
        Err(SettingsError::Forbidden(_))
    ));
    let agent = Principal {
        name: "helper".into(),
        role: Role::Operator,
    };
    let as_agent = AuditContext::new(AuditVia::Mcp, None).with_kind(Some(ActorKind::Agent));
    let refused = within(
        as_agent.clone(),
        settings.save(&agent, 0, lang("pt"), false),
    )
    .await;
    assert!(
        matches!(refused, Err(SettingsError::Forbidden(_))),
        "{refused:?}"
    );
    // A client a person approved acts for that person.
    let as_client = AuditContext::new(AuditVia::Api, None).with_kind(Some(ActorKind::Client));
    assert!(
        within(as_client, settings.save(&agent, 0, lang("pt"), false))
            .await
            .is_ok()
    );
    // Granted by name in the file.
    let (granted, _store, _fake) = setup(Policy {
        agents: vec!["helper".into()],
        ..Policy::default()
    });
    assert!(within(as_agent, granted.save(&agent, 0, lang("pt"), false))
        .await
        .is_ok());
    let (closed, _store, _fake) = setup(Policy {
        enabled: false,
        ..Policy::default()
    });
    assert_eq!(
        closed.save(&operator(), 0, lang("pt"), false).await,
        Err(SettingsError::Off)
    );
}

#[tokio::test]
async fn moving_a_service_with_a_credential_needs_it_given_again() {
    let (settings, _store, _fake) = setup(Policy::default());
    let moved = ServiceRequest {
        id: "films".into(),
        url: Some("http://192.0.2.99:32400".into()),
        ..ServiceRequest::default()
    };
    let refused = settings
        .save(&operator(), 0, Edit::Service(moved.clone()), false)
        .await;
    assert!(
        matches!(refused, Err(SettingsError::Refused(ref r)) if r.field == "token_file"),
        "{refused:?}"
    );
    // The file's own reference, given again on purpose: allowed.
    let again = ServiceRequest {
        token_file: Some("/etc/paapeos/plex.token".into()),
        ..moved.clone()
    };
    settings
        .save(&operator(), 0, Edit::Service(again), false)
        .await
        .unwrap();
    // Another file, outside any allowed directory: refused.
    let elsewhere = ServiceRequest {
        token_file: Some("/etc/shadow".into()),
        ..moved
    };
    let refused = settings
        .save(&operator(), 1, Edit::Service(elsewhere), false)
        .await;
    assert!(matches!(refused, Err(SettingsError::Refused(ref r)) if r.field == "token_file"));
}

#[tokio::test]
async fn back_to_the_file_disable_remove_and_restore() {
    let (settings, _store, fake) = setup(Policy::default());
    let op = operator();
    settings.save(&op, 0, lang("pt"), false).await.unwrap();
    settings
        .save(
            &op,
            1,
            Edit::Reset {
                key: "server.default_lang".into(),
            },
            false,
        )
        .await
        .unwrap();
    assert!(settings.current().overlay.is_empty());
    let last = fake.swapped.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last["server"]["default_lang"].as_str(), Some("es"));
    // Disable the file's service, then take it back.
    settings
        .save(
            &op,
            2,
            Edit::Disable {
                id: "films".into(),
                disabled: true,
            },
            false,
        )
        .await
        .unwrap();
    assert!(service_in(&settings.merged(), "films").is_none());
    assert!(matches!(
        settings
            .save(&op, 3, Edit::Remove { id: "films".into() }, false)
            .await,
        Err(SettingsError::Refused(_))
    ));
    settings
        .save(
            &op,
            3,
            Edit::Disable {
                id: "films".into(),
                disabled: false,
            },
            false,
        )
        .await
        .unwrap();
    assert!(settings.current().overlay.services.is_empty());
    // Go back to version 1.
    settings
        .save(&op, 4, Edit::Restore { version: 1 }, false)
        .await
        .unwrap();
    assert_eq!(settings.current().version, 5);
    assert_eq!(
        settings.current().overlay.default_lang.as_deref(),
        Some("pt")
    );
    let history = settings.history().await.unwrap();
    assert_eq!(history.len(), 5);
    assert_eq!(history[0].version, 5);
    // Nothing to change.
    assert!(matches!(
        settings.save(&op, 5, lang("pt"), false).await,
        Err(SettingsError::Invalid(_))
    ));
}

#[tokio::test]
async fn reset_saves_an_empty_overlay_and_keeps_the_history() {
    let (settings, store, _fake) = setup(Policy::default());
    settings
        .save(&operator(), 0, lang("pt"), false)
        .await
        .unwrap();
    assert_eq!(reset(store.as_ref(), "paaped").await.unwrap(), Some(2));
    let current = load(store.as_ref()).await.unwrap();
    assert!(current.overlay.is_empty());
    assert_eq!(reset(store.as_ref(), "paaped").await.unwrap(), None);
    assert_eq!(store.keys(HISTORY_PREFIX).await.unwrap().len(), 2);
    // An unreadable record is replaced too.
    store.put(CURRENT_KEY, b"{not json".to_vec()).await.unwrap();
    assert!(load(store.as_ref()).await.is_err());
    assert_eq!(reset(store.as_ref(), "paaped").await.unwrap(), Some(3));
    assert!(load(store.as_ref()).await.unwrap().overlay.is_empty());
}
