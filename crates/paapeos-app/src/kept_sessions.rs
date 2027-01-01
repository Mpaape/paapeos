//! Every session in memory, exactly as the store has it.
//!
//! A reverse proxy asks about every file of every page (ADR 85), and each
//! answer needs the session behind it. Reading the state file each time
//! would be too slow, and a copy that is refreshed now and then would let a
//! revoked session in for a while. So [`KeptSessions`] stands between the
//! sessions use case and the store: every write of this process goes
//! through it, one at a time, and what is in memory changes when the store
//! has changed, before the writer is told. The state file belongs to one
//! process, so nothing else writes it.
//!
//! When a write fails, nothing in memory is believed any more and
//! everything is read again.

use paapeos_core::async_trait;
use paapeos_core::ports::{ProviderError, ProviderResult, SessionStore};
use paapeos_core::session::SessionRecord;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, PoisonError, RwLock};

type All = HashMap<String, SessionRecord>;

/// A [`SessionStore`] that answers from memory and writes to another one.
/// At most [`MAX_SESSIONS`](crate::sessions::MAX_SESSIONS) sessions are
/// ever open, so that is all it holds.
pub struct KeptSessions(Arc<Kept>);

struct Kept {
    store: Arc<dyn SessionStore>,
    /// `None`: not read yet, or not to be believed.
    all: RwLock<Option<All>>,
    /// One write, or one reading of everything, at a time.
    turn: tokio::sync::Mutex<()>,
}

/// While it lives, a write is under way; unless it is said to be done,
/// what is in memory is forgotten when it goes.
struct Unsure<'a> {
    kept: &'a Kept,
    done: bool,
}

impl Drop for Unsure<'_> {
    fn drop(&mut self) {
        if !self.done {
            self.kept.set(None);
        }
    }
}

impl Kept {
    fn set(&self, all: Option<All>) {
        *self.all.write().unwrap_or_else(PoisonError::into_inner) = all;
    }

    /// `read` of what is in memory, when something is.
    fn known<T>(&self, read: impl FnOnce(&All) -> T) -> Option<T> {
        let all = self.all.read().unwrap_or_else(PoisonError::into_inner);
        all.as_ref().map(read)
    }

    fn change(&self, change: impl FnOnce(&mut All)) {
        let mut all = self.all.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(all) = all.as_mut() {
            change(all);
        }
    }

    /// Reads everything, unless another request just did.
    async fn load(&self) -> ProviderResult<()> {
        let _turn = self.turn.lock().await;
        if self.known(|_| ()).is_none() {
            let all = self.store.sessions().await?;
            self.set(Some(
                all.into_iter()
                    .map(|record| (record.id.clone(), record))
                    .collect(),
            ));
        }
        Ok(())
    }

    /// Runs `write` in its turn, then `after` with what it answered.
    async fn write<T>(
        &self,
        write: impl Future<Output = ProviderResult<T>>,
        after: impl AsyncFnOnce(&T) -> ProviderResult<()>,
    ) -> ProviderResult<T> {
        let mut unsure = Unsure {
            kept: self,
            done: false,
        };
        let answer = write.await?;
        after(&answer).await?;
        unsure.done = true;
        Ok(answer)
    }

    async fn save(&self, record: &SessionRecord, expected: Option<u64>) -> ProviderResult<bool> {
        let _turn = self.turn.lock().await;
        // Many requests at once renew the same session: all but the first
        // are told so without writing.
        let stored = self.known(|all| all.get(&record.id).map(|stored| stored.version));
        if stored.is_some_and(|stored| stored != expected) {
            return Ok(false);
        }
        self.write(self.store.save(record, expected), async |saved: &bool| {
            if *saved {
                let written = self.store.session(&record.id).await?;
                self.change(|all| {
                    match written {
                        Some(written) => all.insert(record.id.clone(), written),
                        None => all.remove(&record.id),
                    };
                });
            }
            Ok(())
        })
        .await
    }

    async fn remove(&self, id: &str) -> ProviderResult<bool> {
        let _turn = self.turn.lock().await;
        self.write(self.store.remove(id), async |_: &bool| {
            self.change(|all| {
                all.remove(id);
            });
            Ok(())
        })
        .await
    }

    async fn prune(&self, now: u64) -> ProviderResult<usize> {
        let _turn = self.turn.lock().await;
        self.write(self.store.prune(now), async |_: &usize| {
            self.change(|all| all.retain(|_, record| record.expires_at > now));
            Ok(())
        })
        .await
    }
}

/// Runs a write to its end also when whoever asked for it is gone: a
/// request that is dropped half way would leave the store changed and the
/// memory not.
async fn to_the_end<T: Send + 'static>(
    write: impl Future<Output = ProviderResult<T>> + Send + 'static,
) -> ProviderResult<T> {
    tokio::spawn(write)
        .await
        .map_err(|error| ProviderError::Invalid(format!("session store: {error}")))?
}

impl KeptSessions {
    /// Keeps in memory what `store` holds. Nothing else may write to
    /// `store` from now on.
    #[must_use]
    pub fn new(store: Arc<dyn SessionStore>) -> KeptSessions {
        KeptSessions(Arc::new(Kept {
            store,
            all: RwLock::new(None),
            turn: tokio::sync::Mutex::new(()),
        }))
    }
}

#[async_trait]
impl SessionStore for KeptSessions {
    async fn session(&self, id: &str) -> ProviderResult<Option<SessionRecord>> {
        if let Some(found) = self.0.known(|all| all.get(id).cloned()) {
            return Ok(found);
        }
        // One session that cannot be read keeps nobody else out: until it
        // is gone, each is read from the store.
        if self.0.load().await.is_err() {
            return self.0.store.session(id).await;
        }
        match self.0.known(|all| all.get(id).cloned()) {
            Some(found) => Ok(found),
            None => self.0.store.session(id).await,
        }
    }

    async fn sessions(&self) -> ProviderResult<Vec<SessionRecord>> {
        self.0.load().await?;
        match self.0.known(|all| all.values().cloned().collect()) {
            Some(all) => Ok(all),
            None => self.0.store.sessions().await,
        }
    }

    async fn save(&self, record: &SessionRecord, expected: Option<u64>) -> ProviderResult<bool> {
        let (kept, record) = (self.0.clone(), record.clone());
        to_the_end(async move { kept.save(&record, expected).await }).await
    }

    async fn remove(&self, id: &str) -> ProviderResult<bool> {
        let (kept, id) = (self.0.clone(), id.to_string());
        to_the_end(async move { kept.remove(&id).await }).await
    }

    async fn prune(&self, now: u64) -> ProviderResult<usize> {
        let kept = self.0.clone();
        to_the_end(async move { kept.prune(now).await }).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::{Principal, Role};
    use paapeos_core::session::{SecretDigest, SessionKind, SessionSecrets};
    use paapeos_store::MemoryStore;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    fn record(id: &str) -> SessionRecord {
        SessionRecord {
            id: id.to_string(),
            principal: Principal {
                name: "ana".into(),
                role: Role::Viewer,
            },
            origin: "token:00".into(),
            origin_role: Role::Viewer,
            kind: SessionKind::Browser,
            device: String::new(),
            approved_from: None,
            approved_by: None,
            reads: Vec::new(),
            owner_generation: None,
            television: false,
            remember: false,
            created_at: 0,
            last_used_at: 0,
            expires_at: 100,
            secrets: SessionSecrets::new(SecretDigest([1; 32]), 0),
            locked_at: None,
            reopened_at: None,
            approval: None,
            password_of: None,
            unproven: false,
            undone: false,
            never_approves: false,
            version: 0,
        }
    }

    /// Counts what is asked of it, writes slowly, and fails a removal after
    /// carrying it out when told to.
    #[derive(Default)]
    struct Watched {
        inner: MemoryStore,
        reads: AtomicUsize,
        writes: AtomicUsize,
        fails: std::sync::atomic::AtomicBool,
    }

    #[async_trait]
    impl SessionStore for Watched {
        async fn session(&self, id: &str) -> ProviderResult<Option<SessionRecord>> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            self.inner.session(id).await
        }
        async fn sessions(&self) -> ProviderResult<Vec<SessionRecord>> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            self.inner.sessions().await
        }
        async fn save(&self, one: &SessionRecord, expected: Option<u64>) -> ProviderResult<bool> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(20)).await;
            self.inner.save(one, expected).await
        }
        async fn remove(&self, id: &str) -> ProviderResult<bool> {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let removed = self.inner.remove(id).await?;
            if self.fails.load(Ordering::SeqCst) {
                return Err(ProviderError::Unreachable("no answer".into()));
            }
            Ok(removed)
        }
        async fn prune(&self, now: u64) -> ProviderResult<usize> {
            SessionStore::prune(&self.inner, now).await
        }
    }

    fn kept() -> (Arc<Watched>, KeptSessions) {
        let store = Arc::new(Watched::default());
        (store.clone(), KeptSessions::new(store))
    }

    #[tokio::test]
    async fn what_was_written_is_answered_without_the_store() {
        let (store, kept) = kept();
        assert!(kept.save(&record("a"), None).await.unwrap());
        assert_eq!(kept.session("a").await.unwrap().unwrap().version, 1);
        let reads = store.reads.load(Ordering::SeqCst);
        for _ in 0..100 {
            assert!(kept.session("a").await.unwrap().is_some());
            assert!(kept.session("never").await.unwrap().is_none());
        }
        assert_eq!(store.reads.load(Ordering::SeqCst), reads);

        let mut used = kept.session("a").await.unwrap().unwrap();
        used.last_used_at = 60;
        assert!(kept.save(&used, Some(1)).await.unwrap());
        let now = kept.session("a").await.unwrap().unwrap();
        assert_eq!((now.last_used_at, now.version), (60, 2));
        assert_eq!(
            Some(now),
            store.inner.session("a").await.unwrap(),
            "exactly what the store has"
        );

        assert_eq!(kept.prune(100).await.unwrap(), 1);
        assert!(kept.session("a").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_removed_session_is_gone_when_the_removal_returns() {
        let (_, kept) = kept();
        kept.save(&record("a"), None).await.unwrap();
        assert!(kept.session("a").await.unwrap().is_some());
        assert!(kept.remove("a").await.unwrap());
        assert!(kept.session("a").await.unwrap().is_none());
        // A write that read it before does not bring it back.
        assert!(!kept.save(&record("a"), Some(1)).await.unwrap());
        assert!(kept.session("a").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_removal_whose_request_went_away_still_counts() {
        let (store, kept) = kept();
        kept.save(&record("a"), None).await.unwrap();
        assert!(kept.session("a").await.unwrap().is_some());
        // Dropped while the store is at it.
        let gone = tokio::time::timeout(Duration::from_millis(5), kept.remove("a")).await;
        assert!(gone.is_err());
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(store.inner.session("a").await.unwrap().is_none());
        assert!(kept.session("a").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn after_a_write_that_failed_everything_is_read_again() {
        let (store, kept) = kept();
        kept.save(&record("a"), None).await.unwrap();
        assert!(kept.session("a").await.unwrap().is_some());
        store.fails.store(true, Ordering::SeqCst);
        assert!(
            kept.remove("a").await.is_err(),
            "it was removed all the same"
        );
        assert!(kept.session("a").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn of_many_renewals_at_once_one_is_written() {
        let (store, kept) = kept();
        let kept = Arc::new(kept);
        kept.save(&record("a"), None).await.unwrap();
        let read = kept.session("a").await.unwrap().unwrap();
        let writes = store.writes.load(Ordering::SeqCst);
        let saved = futures::future::join_all((0..60).map(|_| {
            let (kept, read) = (kept.clone(), read.clone());
            async move { kept.save(&read, Some(1)).await.unwrap() }
        }))
        .await;
        assert_eq!(saved.into_iter().filter(|saved| *saved).count(), 1);
        assert_eq!(store.writes.load(Ordering::SeqCst), writes + 1);
    }
}
