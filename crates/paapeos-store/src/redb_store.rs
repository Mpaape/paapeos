//! Everything in one redb file: what runs when `[state] path` is set.
//!
//! Three tables:
//!
//! | Table | Key | Value |
//! |---|---|---|
//! | `state` | key text | the caller's bytes |
//! | `audit` | sequence number, from 1 | the event as JSON |
//! | `health` | (service id, unix seconds) | health as one byte |
//!
//! redb calls block, so every call runs on tokio's blocking pool.

use crate::{health_code, health_from, store_error};
use paapeos_core::async_trait;
use paapeos_core::model::{time, AuditEvent, Health, HealthSample};
use paapeos_core::ports::{AuditLog, HealthHistory, ProviderError, ProviderResult, StateStore};
use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};
use std::path::Path;
use std::sync::Arc;

const STATE: TableDefinition<&str, &[u8]> = TableDefinition::new("state");
const AUDIT: TableDefinition<u64, &[u8]> = TableDefinition::new("audit");
const HEALTH: TableDefinition<(&str, u64), u8> = TableDefinition::new("health");

/// A store in one redb file. Cheap to clone; clones share the file.
#[derive(Clone)]
pub struct RedbStore {
    db: Arc<Database>,
}

impl RedbStore {
    /// Opens the file at `path`, creating it (but not its directory) and its
    /// tables when missing.
    ///
    /// # Errors
    ///
    /// When the file cannot be created or opened, is not a redb database,
    /// or is already open in another process.
    pub fn open(path: &Path) -> ProviderResult<RedbStore> {
        let db = Database::create(path).map_err(|error| {
            ProviderError::Invalid(format!("state store {}: {error}", path.display()))
        })?;
        let write = db.begin_write().map_err(store_error)?;
        {
            write.open_table(STATE).map_err(store_error)?;
            write.open_table(AUDIT).map_err(store_error)?;
            write.open_table(HEALTH).map_err(store_error)?;
        }
        write.commit().map_err(store_error)?;
        Ok(RedbStore { db: Arc::new(db) })
    }

    /// Runs a blocking closure on the blocking pool.
    async fn blocking<T, F>(&self, work: F) -> ProviderResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&Database) -> Result<T, redb::Error> + Send + 'static,
    {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || work(&db))
            .await
            .map_err(store_error)?
            .map_err(store_error)
    }
}

#[async_trait]
impl StateStore for RedbStore {
    async fn get(&self, key: &str) -> ProviderResult<Option<Vec<u8>>> {
        let key = key.to_string();
        self.blocking(move |db| {
            let read = db.begin_read()?;
            let table = read.open_table(STATE)?;
            let value = table.get(key.as_str())?.map(|value| value.value().to_vec());
            Ok(value)
        })
        .await
    }

    async fn put(&self, key: &str, value: Vec<u8>) -> ProviderResult<()> {
        let key = key.to_string();
        self.blocking(move |db| {
            let write = db.begin_write()?;
            {
                let mut table = write.open_table(STATE)?;
                table.insert(key.as_str(), value.as_slice())?;
            }
            write.commit()?;
            Ok(())
        })
        .await
    }

    async fn delete(&self, key: &str) -> ProviderResult<()> {
        let key = key.to_string();
        self.blocking(move |db| {
            let write = db.begin_write()?;
            {
                let mut table = write.open_table(STATE)?;
                table.remove(key.as_str())?;
            }
            write.commit()?;
            Ok(())
        })
        .await
    }

    async fn keys(&self, prefix: &str) -> ProviderResult<Vec<String>> {
        let prefix = prefix.to_string();
        self.blocking(move |db| {
            let read = db.begin_read()?;
            let table = read.open_table(STATE)?;
            let mut keys = Vec::new();
            for entry in table.range(prefix.as_str()..)? {
                let (key, _) = entry?;
                let key = key.value();
                if !key.starts_with(prefix.as_str()) {
                    break;
                }
                keys.push(key.to_string());
            }
            Ok(keys)
        })
        .await
    }
}

#[async_trait]
impl AuditLog for RedbStore {
    async fn record(&self, event: AuditEvent) -> ProviderResult<()> {
        let json = serde_json::to_vec(&event).map_err(store_error)?;
        self.blocking(move |db| {
            let write = db.begin_write()?;
            {
                let mut table = write.open_table(AUDIT)?;
                let next = table.last()?.map_or(1, |(key, _)| key.value() + 1);
                table.insert(next, json.as_slice())?;
            }
            write.commit()?;
            Ok(())
        })
        .await
    }

    async fn recent(&self, limit: usize) -> ProviderResult<Vec<AuditEvent>> {
        let rows: Vec<Vec<u8>> = self
            .blocking(move |db| {
                let read = db.begin_read()?;
                let table = read.open_table(AUDIT)?;
                let mut rows = Vec::new();
                for entry in table.iter()?.rev().take(limit) {
                    let (_, value) = entry?;
                    rows.push(value.value().to_vec());
                }
                Ok(rows)
            })
            .await?;
        rows.iter()
            .map(|row| {
                serde_json::from_slice(row)
                    .map_err(|error| ProviderError::Invalid(format!("state store: audit: {error}")))
            })
            .collect()
    }
}

#[async_trait]
impl HealthHistory for RedbStore {
    async fn record(&self, unix: u64, samples: &[(String, Health)]) -> ProviderResult<()> {
        let samples: Vec<(String, u8)> = samples
            .iter()
            .map(|(service, health)| (service.clone(), health_code(*health)))
            .collect();
        self.blocking(move |db| {
            let write = db.begin_write()?;
            {
                let mut table = write.open_table(HEALTH)?;
                for (service, code) in &samples {
                    table.insert((service.as_str(), unix), code)?;
                }
            }
            write.commit()?;
            Ok(())
        })
        .await
    }

    async fn history(&self, service: &str, limit: usize) -> ProviderResult<Vec<HealthSample>> {
        let service = service.to_string();
        self.blocking(move |db| {
            let read = db.begin_read()?;
            let table = read.open_table(HEALTH)?;
            let range = (service.as_str(), 0)..=(service.as_str(), u64::MAX);
            let mut samples = Vec::new();
            for entry in table.range(range)?.rev().take(limit) {
                let (key, code) = entry?;
                let (_, unix) = key.value();
                samples.push(HealthSample {
                    at: time::rfc3339(unix),
                    health: health_from(code.value()),
                });
            }
            Ok(samples)
        })
        .await
    }

    async fn prune(&self, before: u64) -> ProviderResult<usize> {
        self.blocking(move |db| {
            let write = db.begin_write()?;
            let removed;
            {
                let mut table = write.open_table(HEALTH)?;
                let count = table.len()?;
                table.retain(|(_, unix), _| unix >= before)?;
                removed = count - table.len()?;
            }
            write.commit()?;
            Ok(usize::try_from(removed).unwrap_or(usize::MAX))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract;
    use paapeos_core::model::AuditOutcome;

    /// A file in a fresh directory under the system's temporary directory,
    /// removed when dropped.
    struct TempFile(std::path::PathBuf);

    impl TempFile {
        fn new(name: &str) -> TempFile {
            let dir = std::env::temp_dir().join(format!(
                "paapeos-store-{}-{name}-{}",
                std::process::id(),
                time::now_unix()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            TempFile(dir.join("state.redb"))
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            if let Some(dir) = self.0.parent() {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn keeps_state() {
        let file = TempFile::new("state");
        contract::state(&RedbStore::open(&file.0).unwrap()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn keeps_the_audit_log() {
        let file = TempFile::new("audit");
        contract::audit(&RedbStore::open(&file.0).unwrap()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn keeps_and_prunes_the_health_history() {
        let file = TempFile::new("history");
        contract::history(&RedbStore::open(&file.0).unwrap()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn everything_survives_a_reopen() {
        let file = TempFile::new("reopen");
        {
            let store = RedbStore::open(&file.0).unwrap();
            store.put("k", b"v".to_vec()).await.unwrap();
            AuditLog::record(&store, contract::event("a", AuditOutcome::Succeeded))
                .await
                .unwrap();
            HealthHistory::record(&store, 5, &[("web".to_string(), Health::Down)])
                .await
                .unwrap();
        }
        let store = RedbStore::open(&file.0).unwrap();
        assert_eq!(store.get("k").await.unwrap(), Some(b"v".to_vec()));
        AuditLog::record(&store, contract::event("b", AuditOutcome::Succeeded))
            .await
            .unwrap();
        let actors: Vec<String> = store
            .recent(10)
            .await
            .unwrap()
            .into_iter()
            .map(|event| event.actor)
            .collect();
        assert_eq!(actors, vec!["b", "a"], "numbering continues after a reopen");
        let web = store.history("web", 10).await.unwrap();
        assert_eq!(web[0].health, Health::Down);
    }

    #[test]
    fn a_file_that_is_not_a_database_is_refused() {
        let file = TempFile::new("garbage");
        std::fs::write(&file.0, b"not a database at all, just some text").unwrap();
        assert!(RedbStore::open(&file.0).is_err());
    }
}
