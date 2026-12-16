//! The machine pool's store, publishing when a task finishes.

use paapeos_core::async_trait;
use paapeos_core::events::EventKind;
use paapeos_core::pool::{
    Attempt, AttemptKey, Changes, Enrolment, Join, Joined, LogChunk, LogCursor, Machine, MachineId,
    SecretHash, StoreResult, Submission, Submitted, Task, TaskId, TaskQuery,
};
use paapeos_core::ports::{EventSink, MachineRegistry, PoolStore, ProviderResult, TaskStore};
use std::sync::Arc;

/// A [`PoolStore`] that publishes [`EventKind::TaskFinished`] when a commit
/// moves a task into a final state. The pool's own logic is unchanged: this
/// only watches what it writes.
pub struct PublishingPoolStore {
    inner: Arc<dyn PoolStore>,
    events: Arc<dyn EventSink>,
}

impl PublishingPoolStore {
    /// `inner`, publishing to `events`.
    #[must_use]
    pub fn new(inner: Arc<dyn PoolStore>, events: Arc<dyn EventSink>) -> PublishingPoolStore {
        PublishingPoolStore { inner, events }
    }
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
        // final; the commit fails unless that version is still stored.
        let mut finishing = Vec::new();
        for write in &changes.tasks {
            let (task, Some(expected)) = (&write.record, write.expected) else {
                continue;
            };
            if !task.state.is_final() {
                continue;
            }
            if let Ok(Some(stored)) = self.inner.task(task.id).await {
                if stored.version == expected && !stored.state.is_final() {
                    finishing.push((task.id, task.state));
                }
            }
        }
        self.inner.commit(changes).await?;
        for (task, state) in finishing {
            // A publish that fails is counted by the bus; the task's
            // records are the truth either way.
            let _ = self
                .events
                .publish(EventKind::TaskFinished {
                    task: task.0,
                    state: state.slug().to_string(),
                })
                .await;
        }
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
