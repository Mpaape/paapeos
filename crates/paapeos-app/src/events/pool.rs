//! The machine pool's store and audit log, publishing when a task
//! finishes.
//!
//! The store notes which commit moves a task into a final state; the audit
//! log publishes what was noted once the pool's next record is written, so
//! the event never comes before the audit record of what ended the task
//! (ADR 15, "audit first").

use paapeos_core::async_trait;
use paapeos_core::events::EventKind;
use paapeos_core::model::AuditEvent;
use paapeos_core::pool::{
    Attempt, AttemptKey, Changes, Enrolment, Join, Joined, LogChunk, LogCursor, Machine, MachineId,
    SecretHash, StoreResult, Submission, Submitted, Task, TaskId, TaskQuery,
};
use paapeos_core::ports::{
    AuditLog, EventSink, MachineRegistry, PoolStore, ProviderResult, TaskStore,
};
use std::sync::{Arc, Mutex};

/// Finished tasks noted by the store, waiting for the audit record.
type Noted = Arc<Mutex<Vec<EventKind>>>;

/// The pool's store and audit log, wrapped to publish finished tasks.
///
/// # Examples
///
/// ```
/// use paapeos_app::events::{publishing_pool, Bus};
/// use paapeos_core::ports::SystemClock;
/// use paapeos_store::MemoryStore;
/// use std::sync::Arc;
///
/// let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
/// let store = Arc::new(MemoryStore::default());
/// let bus = runtime.block_on(Bus::new(store.clone(), Arc::new(SystemClock), 100, 4))?;
/// let (pool_store, pool_audit) = publishing_pool(store.clone(), store, Arc::new(bus));
/// # let _ = (pool_store, pool_audit);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn publishing_pool(
    store: Arc<dyn PoolStore>,
    audit: Arc<dyn AuditLog>,
    events: Arc<dyn EventSink>,
) -> (Arc<PublishingPoolStore>, Arc<PublishingAuditLog>) {
    let noted = Noted::default();
    (
        Arc::new(PublishingPoolStore {
            inner: store,
            noted: noted.clone(),
        }),
        Arc::new(PublishingAuditLog {
            inner: audit,
            noted,
            events,
        }),
    )
}

/// The pool's audit log: after each record it writes, it publishes the
/// finished tasks the store noted.
pub struct PublishingAuditLog {
    inner: Arc<dyn AuditLog>,
    noted: Noted,
    events: Arc<dyn EventSink>,
}

#[async_trait]
impl AuditLog for PublishingAuditLog {
    async fn record(&self, event: AuditEvent) -> ProviderResult<()> {
        self.inner.record(event).await?;
        let noted: Vec<EventKind> = std::mem::take(
            &mut *self
                .noted
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for kind in noted {
            // A publish that fails is counted by the bus; the task's
            // records and the audit log are the truth either way.
            let _ = self.events.publish(kind).await;
        }
        Ok(())
    }

    async fn recent(&self, limit: usize) -> ProviderResult<Vec<AuditEvent>> {
        self.inner.recent(limit).await
    }
}

/// A [`PoolStore`] that notes [`EventKind::TaskFinished`] when a commit
/// moves a task into a final state, for [`PublishingAuditLog`] to publish.
/// The pool's own logic is unchanged: this only watches what it writes.
pub struct PublishingPoolStore {
    inner: Arc<dyn PoolStore>,
    noted: Noted,
}

#[async_trait]
impl MachineRegistry for PublishingPoolStore {
    async fn machines(&self) -> ProviderResult<Vec<Machine>> {
        self.inner.machines().await
    }
    async fn machine(&self, id: MachineId) -> ProviderResult<Option<Machine>> {
        self.inner.machine(id).await
    }
    async fn authenticate(&self, credential: &SecretHash) -> ProviderResult<Option<MachineId>> {
        self.inner.authenticate(credential).await
    }
    async fn create_enrolment(&self, enrolment: Enrolment) -> StoreResult<()> {
        self.inner.create_enrolment(enrolment).await
    }
    async fn join(&self, join: Join) -> StoreResult<Joined> {
        self.inner.join(join).await
    }
    async fn update_machine(&self, machine: Machine, expected: u64) -> StoreResult<()> {
        self.inner.update_machine(machine, expected).await
    }
    async fn remove_machine(&self, id: MachineId) -> StoreResult<Option<Machine>> {
        self.inner.remove_machine(id).await
    }
    async fn prune_enrolments(&self, before: u64) -> ProviderResult<usize> {
        self.inner.prune_enrolments(before).await
    }
}

#[async_trait]
impl TaskStore for PublishingPoolStore {
    async fn submit(&self, submission: Submission) -> StoreResult<Submitted> {
        self.inner.submit(submission).await
    }
    async fn task(&self, id: TaskId) -> ProviderResult<Option<Task>> {
        self.inner.task(id).await
    }
    async fn tasks(&self, query: TaskQuery) -> ProviderResult<Vec<Task>> {
        self.inner.tasks(query).await
    }
    async fn attempts(&self, task: TaskId) -> ProviderResult<Vec<Attempt>> {
        self.inner.attempts(task).await
    }
    async fn active_attempts(&self) -> ProviderResult<Vec<Attempt>> {
        self.inner.active_attempts().await
    }

    async fn commit(&self, changes: Changes) -> StoreResult<()> {
        // A task finishes when the version this commit replaces was not
        // final; the commit fails unless that version is still stored. When
        // the stored version cannot be read, the task is taken as finishing:
        // an event told twice is better than one lost.
        let mut finishing = Vec::new();
        for write in &changes.tasks {
            let (task, Some(expected)) = (&write.record, write.expected) else {
                continue;
            };
            if !task.state.is_final() {
                continue;
            }
            let ended_now = match self.inner.task(task.id).await {
                Ok(Some(stored)) => stored.version == expected && !stored.state.is_final(),
                Ok(None) => false,
                Err(_) => true,
            };
            if ended_now {
                finishing.push(EventKind::TaskFinished {
                    task: task.id.0,
                    state: task.state.slug().to_string(),
                });
            }
        }
        self.inner.commit(changes).await?;
        self.noted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend(finishing);
        Ok(())
    }

    async fn append_log(
        &self,
        attempt: AttemptKey,
        chunk: LogChunk,
        limit_bytes: u64,
    ) -> StoreResult<bool> {
        self.inner.append_log(attempt, chunk, limit_bytes).await
    }

    async fn logs(
        &self,
        task: TaskId,
        after: Option<LogCursor>,
        limit: usize,
    ) -> ProviderResult<Vec<(AttemptKey, LogChunk)>> {
        self.inner.logs(task, after, limit).await
    }
}
