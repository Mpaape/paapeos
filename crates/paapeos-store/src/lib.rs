#![doc = include_str!("../README.md")]

mod artifacts;
mod bundles;
mod comms;
mod memory;
mod platform;
mod pool;
mod redb_store;
mod settings;
mod study;

pub use artifacts::{DirArtifacts, MemoryArtifacts};
pub use bundles::{DirBundles, MemoryBundles};
pub use memory::{MemoryStore, MEMORY_AUDIT_LIMIT};
pub use redb_store::RedbStore;
pub use settings::StateSettings;

use paapeos_core::model::Health;
use paapeos_core::ports::{
    AppStore, AuditLog, EventLog, HealthHistory, NotificationStore, OutboxStore, PoolStore,
    ProviderError, ProviderResult, SessionStore, StateStore,
};
use std::sync::Arc;

/// The ports, served by one store.
#[derive(Clone)]
pub struct Stores {
    /// Small key-value state.
    pub state: Arc<dyn StateStore>,
    /// The record of who did what.
    pub audit: Arc<dyn AuditLog>,
    /// The sessions of people who signed in.
    pub sessions: Arc<dyn SessionStore>,
    /// How each service was doing over time.
    pub history: Arc<dyn HealthHistory>,
    /// The machine pool's machines, tokens, tasks, attempts and output
    /// (ADR 9). Its tables exist whether or not `[pool]` is enabled.
    pub pool: Arc<dyn PoolStore>,
    /// The installed apps and their manifests (ADR 13). Empty until an
    /// operator installs one.
    pub apps: Arc<dyn AppStore>,
    /// The event log (ADR 15).
    pub events: Arc<dyn EventLog>,
    /// Subscriptions and notifications of each person.
    pub notifications: Arc<dyn NotificationStore>,
    /// The outbox of the communications layer (ADR 18). Its tables exist
    /// whether or not `[comms]` is enabled.
    pub outbox: Arc<dyn OutboxStore>,
    /// Study decks and cards, per person (ADR 26).
    pub study: Arc<dyn paapeos_core::study::StudyStore>,
    /// The pool's artifacts (ADR 29): a directory beside the state file
    /// (`<path>.artifacts`), or memory.
    pub artifacts: Arc<dyn paapeos_core::pool::ArtifactStore>,
    /// The pool's input bundles: a directory beside the state file
    /// (`<path>.bundles`), or memory, which keeps only small ones.
    pub bundles: Arc<dyn paapeos_core::pool::BundleStore>,
    /// Whether the state survives a restart (a file is configured).
    pub persistent: bool,
}

impl Stores {
    fn of<
        T: StateStore
            + AuditLog
            + SessionStore
            + HealthHistory
            + PoolStore
            + AppStore
            + EventLog
            + NotificationStore
            + OutboxStore
            + paapeos_core::study::StudyStore
            + 'static,
    >(
        store: T,
        persistent: bool,
        artifacts: Arc<dyn paapeos_core::pool::ArtifactStore>,
        bundles: Arc<dyn paapeos_core::pool::BundleStore>,
    ) -> Stores {
        let store = Arc::new(store);
        Stores {
            state: store.clone(),
            audit: store.clone(),
            sessions: store.clone(),
            history: store.clone(),
            pool: store.clone(),
            apps: store.clone(),
            events: store.clone(),
            notifications: store.clone(),
            outbox: store.clone(),
            study: store,
            artifacts,
            bundles,
            persistent,
        }
    }
}

/// The version a session gets when it is written over version `expected`.
fn next_version(expected: Option<u64>) -> u64 {
    expected.map_or(1, |version| version.saturating_add(1))
}

/// Opens the store `[state]` asks for: the redb file at `path`, created if
/// missing, or memory when no path is set.
///
/// # Errors
///
/// When the file cannot be created or opened, or is not a redb database.
pub fn open(settings: &StateSettings) -> ProviderResult<Stores> {
    match &settings.path {
        Some(path) => {
            let beside = |suffix: &str| {
                let mut root = path.clone().into_os_string();
                root.push(suffix);
                std::path::PathBuf::from(root)
            };
            Ok(Stores::of(
                RedbStore::open(path)?,
                true,
                Arc::new(DirArtifacts::new(beside(".artifacts"))),
                Arc::new(DirBundles::new(beside(".bundles"))),
            ))
        }
        None => Ok(Stores::of(
            MemoryStore::default(),
            false,
            Arc::new(MemoryArtifacts::default()),
            Arc::new(MemoryBundles::default()),
        )),
    }
}

/// Health as one byte in the history table.
fn health_code(health: Health) -> u8 {
    match health {
        Health::Up => 0,
        Health::Degraded => 1,
        Health::Down => 2,
        Health::Unknown => 3,
    }
}

fn health_from(code: u8) -> Health {
    match code {
        0 => Health::Up,
        1 => Health::Degraded,
        2 => Health::Down,
        _ => Health::Unknown,
    }
}

fn store_error(error: impl std::fmt::Display) -> ProviderError {
    ProviderError::Unreachable(format!("state store: {error}"))
}

#[cfg(test)]
pub(crate) mod contract {
    //! The behaviour every store must have, run against each of them.

    use paapeos_core::model::{AuditEvent, AuditOutcome, Health, Principal, Role};
    use paapeos_core::ports::{AuditLog, HealthHistory, SessionStore, StateStore};
    use paapeos_core::session::{SecretDigest, SessionKind, SessionRecord, SessionSecrets};

    pub(crate) fn event(actor: &str, outcome: AuditOutcome) -> AuditEvent {
        AuditEvent {
            id: String::new(),
            via: None,
            reason: None,
            at: "2026-01-01T00:00:00Z".to_string(),
            actor: actor.to_string(),
            action: "workload.restart".to_string(),
            target: "Deployment web/site".to_string(),
            outcome,
            operation: None,
        }
    }

    pub(crate) async fn state(store: &dyn StateStore) {
        assert_eq!(store.get("prefs/lang").await.unwrap(), None);
        store.put("prefs/lang", b"pt".to_vec()).await.unwrap();
        store.put("prefs/theme", b"dark".to_vec()).await.unwrap();
        store.put("cache/x", b"1".to_vec()).await.unwrap();
        store.put("prefs/lang", b"es".to_vec()).await.unwrap();
        assert_eq!(store.get("prefs/lang").await.unwrap(), Some(b"es".to_vec()));
        assert_eq!(
            store.keys("prefs/").await.unwrap(),
            vec!["prefs/lang".to_string(), "prefs/theme".to_string()]
        );
        store.delete("prefs/lang").await.unwrap();
        store.delete("never/there").await.unwrap();
        assert_eq!(store.get("prefs/lang").await.unwrap(), None);
        assert_eq!(store.keys("").await.unwrap().len(), 2);
    }

    pub(crate) async fn audit(log: &dyn AuditLog) {
        assert!(log.recent(10).await.unwrap().is_empty());
        log.record(event("a", AuditOutcome::Requested))
            .await
            .unwrap();
        log.record(event("a", AuditOutcome::Succeeded))
            .await
            .unwrap();
        log.record(event("b", AuditOutcome::Refused("not allowed".into())))
            .await
            .unwrap();
        let recent = log.recent(2).await.unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].actor, "b", "newest first");
        assert_eq!(recent[1].outcome, AuditOutcome::Succeeded);
        assert_eq!(log.recent(100).await.unwrap().len(), 3);
        assert!(log.recent(0).await.unwrap().is_empty());
        // Every event gets an id when written, larger for a later one.
        let ids: Vec<u64> = log
            .recent(100)
            .await
            .unwrap()
            .iter()
            .map(|event| event.id.parse().expect("a number"))
            .collect();
        assert!(ids.windows(2).all(|pair| pair[0] > pair[1]), "{ids:?}");
    }

    pub(crate) async fn history(history: &dyn HealthHistory) {
        let samples = |health| vec![("web".to_string(), health), ("dns".to_string(), Health::Up)];
        history.record(100, &samples(Health::Up)).await.unwrap();
        history.record(160, &samples(Health::Down)).await.unwrap();
        history
            .record(220, &samples(Health::Degraded))
            .await
            .unwrap();
        let web = history.history("web", 10).await.unwrap();
        assert_eq!(
            web.iter().map(|s| s.health).collect::<Vec<_>>(),
            vec![Health::Degraded, Health::Down, Health::Up],
            "newest first"
        );
        assert_eq!(web[2].at, "1970-01-01T00:01:40Z");
        assert_eq!(history.history("web", 1).await.unwrap().len(), 1);
        assert!(history.history("we", 10).await.unwrap().is_empty());
        assert!(history.history("nothing", 10).await.unwrap().is_empty());
        assert_eq!(history.prune(160).await.unwrap(), 2);
        assert_eq!(history.history("web", 10).await.unwrap().len(), 2);
        assert_eq!(history.history("dns", 10).await.unwrap().len(), 2);
    }

    pub(crate) fn session(id: &str, expires_at: u64) -> SessionRecord {
        SessionRecord {
            id: id.to_string(),
            principal: Principal {
                name: "phone".to_string(),
                role: Role::Operator,
            },
            origin: "token:00112233".to_string(),
            origin_role: Role::Operator,
            kind: SessionKind::Browser,
            device: "Firefox · Android".to_string(),
            approved_from: None,
            approved_by: None,
            reads: Vec::new(),
            owner_generation: None,
            television: false,
            remember: true,
            created_at: 100,
            last_used_at: 100,
            expires_at,
            locked_at: None,
            approval: None,
            undone: false,
            never_approves: false,
            secrets: SessionSecrets::new(SecretDigest([7; 32]), 100),
            version: 0,
        }
    }

    pub(crate) async fn sessions(store: &dyn SessionStore) {
        assert!(store.sessions().await.unwrap().is_empty());
        assert_eq!(store.session("a").await.unwrap(), None);
        let first = session("a", 1_000);
        assert!(store.save(&first, None).await.unwrap(), "a new session");
        assert!(
            !store.save(&first, None).await.unwrap(),
            "a second new session with the same id is refused"
        );
        let stored = store.session("a").await.unwrap().expect("stored");
        assert_eq!(stored.version, 1);
        assert_eq!(stored.device, "Firefox · Android");

        // Two updates based on the same version: the first wins.
        let mut one = stored.clone();
        one.last_used_at = 200;
        let mut two = stored.clone();
        two.last_used_at = 300;
        assert!(store.save(&one, Some(1)).await.unwrap());
        assert!(!store.save(&two, Some(1)).await.unwrap(), "stale");
        let now = store.session("a").await.unwrap().unwrap();
        assert_eq!((now.version, now.last_used_at), (2, 200));
        assert!(!store.save(&session("b", 1), Some(1)).await.unwrap());

        assert!(store.save(&session("b", 500), None).await.unwrap());
        assert_eq!(store.sessions().await.unwrap().len(), 2);
        assert_eq!(store.prune(500).await.unwrap(), 1, "b expires at 500");
        assert!(store.session("b").await.unwrap().is_none());
        assert!(store.remove("a").await.unwrap());
        assert!(!store.remove("a").await.unwrap());
        assert!(store.sessions().await.unwrap().is_empty());
    }
}
