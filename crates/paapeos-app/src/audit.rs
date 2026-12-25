//! What every audit event of one request carries: the front end it came
//! through and the caller's reason (ADR 22).
//!
//! A front end runs a request's work inside [`within`]; the audit log the
//! composition root wraps with [`stamped`] then adds `via` and `reason` to
//! every event written while that work runs, so no use case has to pass
//! them along. An event written outside a request (a background task) has
//! neither.

use paapeos_core::async_trait;
use paapeos_core::model::{clean_reason, AuditEvent, AuditFilter, AuditVia};
use paapeos_core::ports::{AuditLog, ProviderResult};
use std::future::Future;
use std::sync::Arc;

/// How many of the newest events a filtered read of the log looks at.
pub const SCAN_MAX: usize = 10_000;

/// The front end and the reason of one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditContext {
    /// Through which front end the request came.
    pub via: AuditVia,
    /// Why, in the caller's words, already cleaned ([`clean_reason`]).
    /// Untrusted.
    pub reason: Option<String>,
    /// What kind of caller it is, when known: a person, or the kind of
    /// program its credential was issued for (ADR 22). Use cases that
    /// treat programs apart (settings, ADR 30) read it here.
    pub kind: Option<paapeos_core::credentials::ActorKind>,
    /// The first day of the caller's device, while it lasts (ADR 86). What
    /// such a device may not do is asked with
    /// [`crate::sessions::FirstDay::over`].
    pub first_day: Option<crate::sessions::FirstDay>,
    /// Whether all that says who it is, is the cookie of a browser session
    /// whose holder did not prove who they are just now: it may be a copy.
    /// What would let somebody in for good asks for more (ADR 12, 84).
    pub cookie_alone: bool,
}

impl AuditContext {
    /// A context for `via`, with `reason` cleaned. The kind of caller is
    /// the one of the request already running, if any, and so is what is
    /// known of them: a context made inside another (MCP's, inside the
    /// request's) keeps who is calling.
    #[must_use]
    pub fn new(via: AuditVia, reason: Option<&str>) -> AuditContext {
        AuditContext {
            via,
            reason: reason.and_then(clean_reason),
            kind: current().and_then(|context| context.kind),
            first_day: current().and_then(|context| context.first_day),
            cookie_alone: current().is_some_and(|context| context.cookie_alone),
        }
    }

    /// The same context, for a caller of `kind`.
    #[must_use]
    pub fn with_kind(mut self, kind: Option<paapeos_core::credentials::ActorKind>) -> AuditContext {
        self.kind = kind;
        self
    }

    /// The same context, for a device in its first day.
    #[must_use]
    pub fn with_first_day(mut self, day: Option<crate::sessions::FirstDay>) -> AuditContext {
        self.first_day = day;
        self
    }

    /// The same context, for a caller of whom only a cookie is known.
    #[must_use]
    pub fn with_cookie_alone(mut self, cookie_alone: bool) -> AuditContext {
        self.cookie_alone = cookie_alone;
        self
    }
}

tokio::task_local! {
    static CONTEXT: AuditContext;
}

/// Runs `work` as part of a request with `context`: every event written
/// while it runs, on this task, carries it.
pub async fn within<F: Future>(context: AuditContext, work: F) -> F::Output {
    CONTEXT.scope(context, work).await
}

/// The context of the request running now, if any.
#[must_use]
pub fn current() -> Option<AuditContext> {
    CONTEXT.try_with(Clone::clone).ok()
}

/// `inner`, adding to each event the context of the request it was written
/// in. What an event already says is kept.
#[must_use]
pub fn stamped(inner: Arc<dyn AuditLog>) -> Arc<dyn AuditLog> {
    Arc::new(Stamped { inner })
}

struct Stamped {
    inner: Arc<dyn AuditLog>,
}

#[async_trait]
impl AuditLog for Stamped {
    async fn record(&self, mut event: AuditEvent) -> ProviderResult<()> {
        if let Some(context) = current() {
            event.via = event.via.or(Some(context.via));
            if event.reason.is_none() {
                event.reason = context.reason;
            }
        }
        event.reason = event.reason.as_deref().and_then(clean_reason);
        self.inner.record(event).await
    }

    async fn recent(&self, limit: usize) -> ProviderResult<Vec<AuditEvent>> {
        self.inner.recent(limit).await
    }
}

/// The newest `limit` events of `log` that `filter` lets through, newest
/// first, among the [`SCAN_MAX`] newest, each as `told` tells it: the filter
/// finds nothing the reader is not told.
///
/// # Errors
///
/// When the log cannot be read.
pub async fn query(
    log: &dyn AuditLog,
    filter: &AuditFilter,
    limit: usize,
    told: impl Fn(AuditEvent) -> AuditEvent,
) -> ProviderResult<Vec<AuditEvent>> {
    let newest = if filter.is_empty() { limit } else { SCAN_MAX };
    Ok(log
        .recent(newest)
        .await?
        .into_iter()
        .map(told)
        .filter(|event| filter.matches(event))
        .take(limit)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::AuditOutcome;
    use paapeos_store::MemoryStore;

    fn event(actor: &str) -> AuditEvent {
        AuditEvent {
            id: String::new(),
            at: "2026-12-17T10:00:00Z".into(),
            actor: actor.into(),
            action: "credential.create".into(),
            target: "agent credential hermes".into(),
            outcome: AuditOutcome::Succeeded,
            via: None,
            reason: None,
            operation: None,
        }
    }

    #[tokio::test]
    async fn events_of_a_request_carry_its_front_end_and_reason() {
        let store = Arc::new(MemoryStore::default());
        let log = stamped(store.clone());
        log.record(event("outside")).await.unwrap();
        within(
            AuditContext::new(AuditVia::Mcp, Some("rotate\u{1b}[2J the key")),
            log.record(event("inside")),
        )
        .await
        .unwrap();
        let all = log.recent(10).await.unwrap();
        assert_eq!(all[0].via, Some(AuditVia::Mcp));
        assert_eq!(all[0].reason.as_deref(), Some("rotate [2J the key"));
        assert_eq!((all[1].via, all[1].reason.as_deref()), (None, None));
    }

    #[tokio::test]
    async fn the_log_is_filtered() {
        let store = Arc::new(MemoryStore::default());
        for actor in ["a", "b", "a"] {
            store.record(event(actor)).await.unwrap();
        }
        let filter = AuditFilter {
            actor: Some("a".into()),
            ..AuditFilter::default()
        };
        let found = query(store.as_ref(), &filter, 10, |event| event)
            .await
            .unwrap();
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|event| event.actor == "a"));
        let one = query(store.as_ref(), &filter, 1, |event| event).await;
        assert_eq!(one.unwrap().len(), 1);
    }
}
