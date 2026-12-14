//! Everything in memory: what runs when no `[state] path` is set.

use crate::{health_code, health_from};
use paapeos_core::async_trait;
use paapeos_core::model::{time, AuditEvent, Health, HealthSample};
use paapeos_core::ports::{AuditLog, HealthHistory, ProviderResult, StateStore};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, MutexGuard};

/// The most audit events kept in memory; the oldest are dropped beyond it.
/// A file store keeps every event.
pub const MEMORY_AUDIT_LIMIT: usize = 10_000;

#[derive(Default)]
struct Inner {
    state: BTreeMap<String, Vec<u8>>,
    audit: VecDeque<AuditEvent>,
    /// (service id, unix seconds) → health code.
    history: BTreeMap<(String, u64), u8>,
}

/// A store that lives as long as the process. Safe to share between tasks.
#[derive(Default)]
pub struct MemoryStore {
    inner: Mutex<Inner>,
}

impl MemoryStore {
    /// A poisoned lock only means another task panicked mid-update of plain
    /// maps, which stay usable.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[async_trait]
impl StateStore for MemoryStore {
    async fn get(&self, key: &str) -> ProviderResult<Option<Vec<u8>>> {
        Ok(self.lock().state.get(key).cloned())
    }

    async fn put(&self, key: &str, value: Vec<u8>) -> ProviderResult<()> {
        self.lock().state.insert(key.to_string(), value);
        Ok(())
    }

    async fn delete(&self, key: &str) -> ProviderResult<()> {
        self.lock().state.remove(key);
        Ok(())
    }

    async fn keys(&self, prefix: &str) -> ProviderResult<Vec<String>> {
        Ok(self
            .lock()
            .state
            .range(prefix.to_string()..)
            .map(|(key, _)| key)
            .take_while(|key| key.starts_with(prefix))
            .cloned()
            .collect())
    }
}

#[async_trait]
impl AuditLog for MemoryStore {
    async fn record(&self, event: AuditEvent) -> ProviderResult<()> {
        let mut inner = self.lock();
        if inner.audit.len() == MEMORY_AUDIT_LIMIT {
            inner.audit.pop_front();
        }
        inner.audit.push_back(event);
        Ok(())
    }

    async fn recent(&self, limit: usize) -> ProviderResult<Vec<AuditEvent>> {
        Ok(self
            .lock()
            .audit
            .iter()
            .rev()
            .take(limit)
            .cloned()
            .collect())
    }
}

#[async_trait]
impl HealthHistory for MemoryStore {
    async fn record(&self, unix: u64, samples: &[(String, Health)]) -> ProviderResult<()> {
        let mut inner = self.lock();
        for (service, health) in samples {
            inner
                .history
                .insert((service.clone(), unix), health_code(*health));
        }
        Ok(())
    }

    async fn history(&self, service: &str, limit: usize) -> ProviderResult<Vec<HealthSample>> {
        let inner = self.lock();
        let range = (service.to_string(), 0)..=(service.to_string(), u64::MAX);
        Ok(inner
            .history
            .range(range)
            .rev()
            .take(limit)
            .map(|((_, unix), code)| HealthSample {
                at: time::rfc3339(*unix),
                health: health_from(*code),
            })
            .collect())
    }

    async fn prune(&self, before: u64) -> ProviderResult<usize> {
        let mut inner = self.lock();
        let count = inner.history.len();
        inner.history.retain(|(_, unix), _| *unix >= before);
        Ok(count - inner.history.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract;
    use paapeos_core::model::AuditOutcome;

    #[tokio::test]
    async fn keeps_state() {
        contract::state(&MemoryStore::default()).await;
    }

    #[tokio::test]
    async fn keeps_the_audit_log() {
        contract::audit(&MemoryStore::default()).await;
    }

    #[tokio::test]
    async fn keeps_and_prunes_the_health_history() {
        contract::history(&MemoryStore::default()).await;
    }

    #[tokio::test]
    async fn drops_the_oldest_audit_events_beyond_the_limit() {
        let store = MemoryStore::default();
        for index in 0..=MEMORY_AUDIT_LIMIT {
            AuditLog::record(
                &store,
                contract::event(&index.to_string(), AuditOutcome::Succeeded),
            )
            .await
            .unwrap();
        }
        let all = store.recent(usize::MAX).await.unwrap();
        assert_eq!(all.len(), MEMORY_AUDIT_LIMIT);
        assert_eq!(all[0].actor, MEMORY_AUDIT_LIMIT.to_string());
        assert_eq!(all.last().unwrap().actor, "1");
    }
}
