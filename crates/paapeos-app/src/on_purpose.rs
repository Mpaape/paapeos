//! What an operator said was stopped on purpose (ADR 63): it does not alarm,
//! for a time or until it comes back.
//!
//! A mark is on the id of an item that needs attention, which is the same
//! whichever source says that the thing stopped: `service:films` holds for
//! its health, its check and the alert about it. While it holds, the item is
//! in a list of its own, out of the headline, and nobody is told of it.

use crate::Service;
use paapeos_core::api::{Attention, AttentionKind};
use paapeos_core::model::{time, App, AuditEvent, AuditOutcome, Health, OnPurpose, Principal};
use paapeos_core::ports::{ProviderResult, StateStore};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use tokio::sync::Mutex;

/// Where the marks are kept in the state store, one record each.
const KEPT: &str = "attention/on_purpose/";

/// For how long something has to be back before its mark goes, in seconds:
/// one good answer is no return (ADR 63).
const BACK: u64 = 60;

/// For how long a mark waits for its thing to stop, in seconds.
const AHEAD: u64 = 3600;

/// The audit name of saying that something was stopped on purpose.
pub const STOP_AUDIT: &str = "attention.stop";
/// The audit name of taking a mark back.
pub const RESUME_AUDIT: &str = "attention.resume";

/// The most hours a mark may hold: a year.
pub const HOURS_MAX: u64 = 366 * 24;

/// Why a mark was not made or taken back.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PurposeError {
    /// Nothing that needs attention, as the caller sees it, has that id.
    NotFound,
    /// Nothing was changed: the state or the audit log failed.
    Unavailable(String),
}

#[derive(Default)]
struct Held {
    /// Whether the store was read.
    read: bool,
    marks: BTreeMap<String, OnPurpose>,
    /// The things that were seen away since they were marked.
    away: BTreeSet<String>,
    /// Since when each is back.
    back: BTreeMap<String, u64>,
}

/// The marks, shared by every view of the service.
#[derive(Default)]
pub(crate) struct Marks(Mutex<Held>);

fn key(id: &str) -> String {
    let digest = Sha256::digest(id.as_bytes());
    let hash: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("{KEPT}{hash}")
}

fn holds(mark: &OnPurpose, now: u64) -> bool {
    let until = mark.until.as_deref().and_then(time::unix);
    until.is_none_or(|until| now < until)
}

impl Held {
    async fn load(&mut self, store: Option<&dyn StateStore>) -> ProviderResult<()> {
        let Some(store) = store.filter(|_| !self.read) else {
            return Ok(());
        };
        for key in store.keys(KEPT).await? {
            let bytes = store.get(&key).await?.unwrap_or_default();
            if let Ok(mark) = serde_json::from_slice::<OnPurpose>(&bytes) {
                self.marks.insert(mark.id.clone(), mark);
            }
        }
        self.read = true;
        Ok(())
    }

    async fn forget(&mut self, store: Option<&dyn StateStore>, id: &str) -> ProviderResult<()> {
        if let Some(store) = store {
            store.delete(&key(id)).await?;
        }
        self.marks.remove(id);
        self.away.remove(id);
        self.back.remove(id);
        Ok(())
    }
}

impl Marks {
    /// The marks that hold at `now`. Those that ended are forgotten.
    pub async fn now(&self, store: Option<&dyn StateStore>, now: u64) -> Vec<OnPurpose> {
        let mut held = self.0.lock().await;
        if let Err(error) = held.load(store).await {
            tracing::warn!(%error, "what was stopped on purpose cannot be read");
        }
        let ended = held.marks.values().filter(|mark| !holds(mark, now));
        let ended: Vec<String> = ended.map(|mark| mark.id.clone()).collect();
        for id in ended {
            if let Err(error) = held.forget(store, &id).await {
                tracing::warn!(%error, "a mark that ended is still kept");
            }
        }
        let marks = held.marks.values().filter(|mark| holds(mark, now));
        marks.cloned().collect()
    }

    /// Takes away the marks that last until their thing is back, once it is:
    /// `failing` are the ids that still fail or cannot be read at `now`. One
    /// marked before it stops has [`AHEAD`] to do so.
    pub async fn seen(&self, store: Option<&dyn StateStore>, failing: &BTreeSet<String>, now: u64) {
        let mut held = self.0.lock().await;
        let lasting = held.marks.values().filter(|mark| mark.until.is_none());
        let lasting: Vec<(String, u64)> = lasting
            .map(|mark| (mark.id.clone(), time::unix(&mark.at).unwrap_or(0)))
            .collect();
        for (id, marked) in lasting {
            if failing.contains(&id) {
                held.back.remove(&id);
                held.away.insert(id);
                continue;
            }
            if !held.away.contains(&id) && now.saturating_sub(marked) < AHEAD {
                continue;
            }
            let since = *held.back.entry(id.clone()).or_insert(now);
            if now.saturating_sub(since) >= BACK {
                if let Err(error) = held.forget(store, &id).await {
                    tracing::warn!(%error, "the mark of what is back is still kept");
                }
            }
        }
    }

    async fn put(&self, store: Option<&dyn StateStore>, mark: OnPurpose) -> ProviderResult<()> {
        let mut held = self.0.lock().await;
        held.load(store).await?;
        if let Some(store) = store {
            let bytes = serde_json::to_vec(&mark).unwrap_or_default();
            store.put(&key(&mark.id), bytes).await?;
        }
        held.back.remove(&mark.id);
        held.marks.insert(mark.id.clone(), mark);
        Ok(())
    }

    async fn take(&self, store: Option<&dyn StateStore>, id: &str) -> ProviderResult<bool> {
        let mut held = self.0.lock().await;
        held.load(store).await?;
        let there = held.marks.contains_key(id);
        if there {
            held.forget(store, id).await?;
        }
        Ok(there)
    }
}

/// Whether one of `marks` is on `item`: on what it is about, or on the
/// service that fails to answer.
pub(crate) fn is_on(marks: &[OnPurpose], item: &Attention) -> bool {
    let service = item.source.as_ref();
    let service = service.filter(|_| item.kind == AttentionKind::Provider);
    let service = service.map(|id| format!("service:{id}"));
    marks
        .iter()
        .any(|mark| mark.id == item.id || Some(&mark.id) == service.as_ref())
}

impl Service {
    fn state_kept(&self) -> Option<&dyn StateStore> {
        self.state_store.as_deref()
    }

    /// What is marked as stopped on purpose at `now`.
    pub(crate) async fn marks(&self, now: u64) -> Vec<OnPurpose> {
        self.on_purpose.now(self.state_kept(), now).await
    }

    /// Takes away the marks of what is back, by what this reading says:
    /// `items` need attention, and `whole` says that every source answered.
    /// Only the whole service knows; a view of it sees a part.
    pub(crate) async fn marks_seen(&self, items: &[Attention], whole: bool, now: u64) {
        if self.is_a_view() || !whole {
            return;
        }
        let mut failing: BTreeSet<String> = items.iter().map(|item| item.id.clone()).collect();
        // A service that is only asked how it is has no item of its own.
        let (_, statuses) = self.services_cache.peek_at(None).unwrap_or_else(|| {
            // Not asked yet: nothing says that any is back.
            (std::time::Instant::now(), Vec::new())
        });
        let is_up = |id: &str| {
            let status = statuses.iter().find(|status| status.service.id == id);
            status.is_some_and(|status| status.health == Health::Up)
        };
        let away = self
            .services
            .iter()
            .filter(|service| self.is_sampled(service));
        let away = away.filter(|service| !is_up(&service.id));
        failing.extend(away.map(|service| format!("service:{}", service.id)));
        self.on_purpose.seen(self.state_kept(), &failing, now).await;
    }

    /// The services an operator said were stopped on purpose.
    pub(crate) async fn services_on_purpose(&self, now: u64) -> BTreeSet<String> {
        let marks = self.marks(now).await.into_iter();
        let services = marks.filter_map(|mark| Some(mark.id.strip_prefix("service:")?.to_string()));
        services.collect()
    }

    /// `apps` for a page that draws an alarm on what does not answer: one that
    /// was stopped on purpose, by `marks`, is as one nobody asked.
    #[must_use]
    pub fn calm(&self, mut apps: Vec<App>, marks: &[OnPurpose]) -> Vec<App> {
        let known = crate::alerts::Known {
            services: &self.services,
            ..Default::default()
        };
        for app in &mut apps {
            let id = known.app(&app.name, Some(&app.url)).id;
            let marked = |mark: &OnPurpose| mark.id == id || mark.title == app.name;
            if app.health != Health::Up && marks.iter().any(marked) {
                app.health = Health::Unknown;
            }
        }
        apps
    }

    /// What `id` names among what `self` shows: something that needs
    /// attention, or a service that does not answer.
    async fn named_by(&self, id: &str) -> Option<String> {
        let overview = self.overview().await;
        if let Some(item) = overview.attention.iter().find(|item| item.id == id) {
            return Some(item.title.clone());
        }
        let marked = overview.on_purpose.iter().find(|mark| mark.id == id);
        if let Some(mark) = marked {
            return Some(mark.title.clone());
        }
        let service = id.strip_prefix("service:")?;
        let service = self.services.iter().find(|one| one.id == service)?;
        Some(service.name.clone())
    }

    async fn audited(
        &self,
        actor: &Principal,
        action: &str,
        target: &str,
        outcome: AuditOutcome,
    ) -> Result<(), PurposeError> {
        let Some(audit) = &self.audit_log else {
            return Err(PurposeError::Unavailable(
                "no audit log is configured, so no action is carried out".to_string(),
            ));
        };
        let event = AuditEvent {
            id: String::new(),
            via: None,
            reason: None,
            at: time::rfc3339(time::now_unix()),
            actor: actor.name.clone(),
            action: action.to_string(),
            target: crate::comms::clean(target, 300),
            outcome,
            operation: None,
        };
        audit.record(event).await.map_err(|error| {
            PurposeError::Unavailable(format!("the audit log could not be written: {error}"))
        })
    }

    /// Says that what `id` names was stopped on purpose, for `hours` or,
    /// without them, until it comes back. The caller has the right to act.
    ///
    /// # Errors
    ///
    /// [`PurposeError::NotFound`] when nothing they see has that id;
    /// [`PurposeError::Unavailable`] when it cannot be kept or audited.
    pub async fn stop_on_purpose(
        &self,
        actor: &Principal,
        id: &str,
        hours: Option<u64>,
    ) -> Result<OnPurpose, PurposeError> {
        let title = self.named_by(id).await.ok_or(PurposeError::NotFound)?;
        self.audited(actor, STOP_AUDIT, &title, AuditOutcome::Requested)
            .await?;
        let now = time::now_unix();
        let hours = hours.map(|hours| hours.clamp(1, HOURS_MAX));
        let mark = OnPurpose {
            id: id.to_string(),
            title: title.clone(),
            by: actor.name.clone(),
            at: time::rfc3339(now),
            until: hours.map(|hours| time::rfc3339(now + hours * 3600)),
        };
        let kept = self.on_purpose.put(self.state_kept(), mark.clone()).await;
        self.after_a_mark(actor, STOP_AUDIT, &title, kept).await?;
        Ok(mark)
    }

    /// Takes the mark of `id` back: it alarms again.
    ///
    /// # Errors
    ///
    /// As [`stop_on_purpose`](Self::stop_on_purpose).
    pub async fn resume_attention(&self, actor: &Principal, id: &str) -> Result<(), PurposeError> {
        let title = self.named_by(id).await.ok_or(PurposeError::NotFound)?;
        self.audited(actor, RESUME_AUDIT, &title, AuditOutcome::Requested)
            .await?;
        let taken = self.on_purpose.take(self.state_kept(), id).await;
        let there = matches!(taken, Ok(true));
        self.after_a_mark(actor, RESUME_AUDIT, &title, taken.map(|_| ()))
            .await?;
        there.then_some(()).ok_or(PurposeError::NotFound)
    }

    /// Writes down how it went, and lets every reader see it at once.
    async fn after_a_mark(
        &self,
        actor: &Principal,
        action: &str,
        title: &str,
        kept: ProviderResult<()>,
    ) -> Result<(), PurposeError> {
        let outcome = match &kept {
            Ok(()) => AuditOutcome::Succeeded,
            Err(error) => AuditOutcome::Failed(error.to_string()),
        };
        for service in [self, self.whole()] {
            service.caches.overview.clear();
        }
        self.audited(actor, action, title, outcome).await?;
        kept.map_err(|error| PurposeError::Unavailable(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_store::MemoryStore;

    const NOW: u64 = 1_798_761_600;

    fn mark(until: Option<u64>) -> OnPurpose {
        OnPurpose {
            id: "service:films".into(),
            title: "Films".into(),
            by: "ops".into(),
            at: time::rfc3339(NOW),
            until: until.map(time::rfc3339),
        }
    }

    #[tokio::test]
    async fn a_mark_ends_when_its_time_is_over_or_its_thing_is_back() {
        let store = MemoryStore::default();
        let marks = Marks::default();
        let kept: Option<&dyn StateStore> = Some(&store);
        marks.put(kept, mark(Some(NOW + 3600))).await.unwrap();
        assert_eq!(marks.now(kept, NOW + 3599).await.len(), 1);
        assert!(marks.now(kept, NOW + 3600).await.is_empty());
        assert!(store.keys(KEPT).await.unwrap().is_empty());

        let away = BTreeSet::from(["service:films".to_string()]);
        let none = BTreeSet::new();
        marks.put(kept, mark(None)).await.unwrap();
        // Marked before it stops, it is not taken for one that is back.
        marks.seen(kept, &none, NOW + 60).await;
        marks.seen(kept, &none, NOW + 600).await;
        marks.seen(kept, &away, NOW + 900).await;
        // One good answer is no return.
        marks.seen(kept, &none, NOW + 1000).await;
        marks.seen(kept, &away, NOW + 1060).await;
        assert_eq!(marks.now(kept, NOW + 1060).await.len(), 1);
        marks.seen(kept, &none, NOW + 1120).await;
        marks.seen(kept, &none, NOW + 1180).await;
        assert!(marks.now(kept, NOW + 1180).await.is_empty());
    }
}
