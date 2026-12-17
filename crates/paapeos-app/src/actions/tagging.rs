//! Every audit event written while an operation runs carries its id.
//!
//! The use cases (the pool, the apps, the communications layer, the
//! restart) write their own events, as they always have; the catalog runs
//! them inside [`within`], and the audit log they write to is wrapped in
//! [`Tagged`], which adds the operation's id to each event. No use case
//! needs to know about operations.

use async_trait::async_trait;
use paapeos_core::model::AuditEvent;
use paapeos_core::ports::{AuditLog, ProviderResult};
use std::future::Future;
use std::sync::Arc;

tokio::task_local! {
    static OPERATION: String;
}

/// Runs `work` as part of the operation `id`.
pub async fn within<F: Future>(id: &str, work: F) -> F::Output {
    OPERATION.scope(id.to_string(), work).await
}

/// The operation the current task runs for, if any.
#[must_use]
pub fn current() -> Option<String> {
    OPERATION.try_with(Clone::clone).ok()
}

/// An audit log that adds the current operation's id to every event.
pub struct Tagged {
    inner: Arc<dyn AuditLog>,
}

/// `audit`, tagging its events with the operation they belong to.
#[must_use]
pub fn tagged(audit: Arc<dyn AuditLog>) -> Arc<dyn AuditLog> {
    Arc::new(Tagged { inner: audit })
}

#[async_trait]
impl AuditLog for Tagged {
    async fn record(&self, mut event: AuditEvent) -> ProviderResult<()> {
        if event.operation.is_none() {
            event.operation = current();
        }
        self.inner.record(event).await
    }

    async fn recent(&self, limit: usize) -> ProviderResult<Vec<AuditEvent>> {
        self.inner.recent(limit).await
    }
}
