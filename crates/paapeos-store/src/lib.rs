#![doc = include_str!("../README.md")]

mod memory;
mod platform;
mod pool;
mod redb_store;
mod settings;

pub use memory::{MemoryStore, MEMORY_AUDIT_LIMIT};
pub use redb_store::RedbStore;
pub use settings::StateSettings;

use paapeos_core::model::Health;
use paapeos_core::ports::{
    AppStore, AuditLog, EventLog, HealthHistory, NotificationStore, PoolStore, ProviderError,
    ProviderResult, StateStore,
};
use std::sync::Arc;

/// The ports, served by one store.
#[derive(Clone)]
pub struct Stores {
    /// Small key-value state.
    pub state: Arc<dyn StateStore>,
    /// The record of who did what.
    pub audit: Arc<dyn AuditLog>,
    /// How each service was doing over time.
    pub history: Arc<dyn HealthHistory>,
    /// The machine pool's machines, tokens, tasks, attempts and output
    /// (ADR 9). Its tables exist whether or not `[pool]` is enabled.
    pub pool: Arc<dyn PoolStore>,
    /// The installed apps and their manifests (ADR 12). Empty until an
    /// operator installs one.
    pub apps: Arc<dyn AppStore>,
    /// The event log (ADR 14).
    pub events: Arc<dyn EventLog>,
    /// Subscriptions and notifications of each person.
    pub notifications: Arc<dyn NotificationStore>,
    /// Whether the state survives a restart (a file is configured).
    pub persistent: bool,
}

impl Stores {
    fn of<
        T: StateStore
            + AuditLog
            + HealthHistory
            + PoolStore
            + AppStore
            + EventLog
            + NotificationStore
            + 'static,
    >(
        store: T,
        persistent: bool,
    ) -> Stores {
        let store = Arc::new(store);
        Stores {
            state: store.clone(),
            audit: store.clone(),
            history: store.clone(),
            pool: store.clone(),
            apps: store.clone(),
            events: store.clone(),
            notifications: store,
            persistent,
        }
    }
}

/// Opens the store `[state]` asks for: the redb file at `path`, created if
/// missing, or memory when no path is set.
///
/// # Errors
///
/// When the file cannot be created or opened, or is not a redb database.
pub fn open(settings: &StateSettings) -> ProviderResult<Stores> {
    match &settings.path {
        Some(path) => Ok(Stores::of(RedbStore::open(path)?, true)),
        None => Ok(Stores::of(MemoryStore::default(), false)),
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

    use paapeos_core::model::{AuditEvent, AuditOutcome, Health};
    use paapeos_core::ports::{AuditLog, HealthHistory, StateStore};

    pub(crate) fn event(actor: &str, outcome: AuditOutcome) -> AuditEvent {
        AuditEvent {
            at: "2026-01-01T00:00:00Z".to_string(),
            actor: actor.to_string(),
            action: "workload.restart".to_string(),
            target: "Deployment web/site".to_string(),
            outcome,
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
}
