//! Everything in memory: what runs when no `[state] path` is set.

use crate::comms as outbox;
use crate::platform;
use crate::pool::{self as records, inverted, within, Entry, Table, Tables, TablesMut};
use crate::{health_code, health_from, series};
use paapeos_core::apps::{AppId, AppRecord, ManifestRevision};
use paapeos_core::async_trait;
use paapeos_core::comms::{
    CentreNotice, ChannelStats, Delivery, DeliveryId, DigestMerge, Enqueued, MessageId, NewMessage,
    OutboxQuery, StoredMessage,
};
use paapeos_core::events::{Event, EventKind, EventPage, Notification, Topic};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Health, HealthSample};
use paapeos_core::pool::{
    Attempt, AttemptKey, Changes, Enrolment, Join, Joined, LogChunk, LogCursor, Machine, MachineId,
    SecretHash, StoreResult, Submission, Submitted, Task, TaskId, TaskQuery,
};
use paapeos_core::ports::OutboxStore;
use paapeos_core::ports::{AppStore, EventLog, NotificationStore};
use paapeos_core::ports::{
    AuditLog, HealthHistory, MachineRegistry, MeasureKey, ProviderResult, Resolution, SessionStore,
    StateStore, TaskStore, MEASURE_KEYS,
};
use paapeos_core::session::SessionRecord;
use std::collections::{BTreeMap, VecDeque};
use std::ops::Bound;
use std::sync::{Mutex, MutexGuard};

/// The most audit events kept in memory. Beyond it the oldest refusal is
/// dropped first, so refusals (which any signed-in caller can cause) never
/// push out an action that was requested, succeeded or failed while a
/// refusal is left to drop; only then the oldest event goes. A file store
/// keeps every event.
pub const MEMORY_AUDIT_LIMIT: usize = 10_000;

#[derive(Default)]
struct Inner {
    state: BTreeMap<String, Vec<u8>>,
    audit: VecDeque<AuditEvent>,
    /// The id of the last audit event written.
    audit_seq: u64,
    /// (service id, unix seconds) → health code.
    history: BTreeMap<(String, u64), u8>,
    /// (thing, measure, resolution) → a ring of means.
    measures: BTreeMap<(String, u8, u8), Vec<u8>>,
    /// Session id → session.
    sessions: BTreeMap<String, SessionRecord>,
    /// The pool's tables.
    pool: PoolTables,
}

/// The pool's tables, each a sorted map of bytes.
type PoolTables = BTreeMap<Table, BTreeMap<Vec<u8>, Vec<u8>>>;

impl Tables for PoolTables {
    fn get(&self, table: Table, key: &[u8]) -> ProviderResult<Option<Vec<u8>>> {
        Ok(self.get(&table).and_then(|rows| rows.get(key)).cloned())
    }

    fn scan(
        &self,
        table: Table,
        from: Bound<&[u8]>,
        to: Bound<&[u8]>,
        reverse: bool,
        limit: usize,
    ) -> ProviderResult<Vec<Entry>> {
        let Some(rows) = self.get(&table) else {
            return Ok(Vec::new());
        };
        if inverted(from, to) {
            return Ok(Vec::new());
        }
        let range = rows.range::<[u8], _>((from, to));
        let entry = |(key, value): (&Vec<u8>, &Vec<u8>)| (key.clone(), value.clone());
        Ok(if reverse {
            range.rev().take(limit).map(entry).collect()
        } else {
            range.take(limit).map(entry).collect()
        })
    }
}

/// Writes waiting on top of the tables: what a call reads includes them,
/// and they reach the tables only if the whole call succeeds.
struct Pending<'a> {
    tables: &'a PoolTables,
    writes: BTreeMap<(Table, Vec<u8>), Option<Vec<u8>>>,
}

impl Pending<'_> {
    fn apply(writes: BTreeMap<(Table, Vec<u8>), Option<Vec<u8>>>, tables: &mut PoolTables) {
        for ((table, key), value) in writes {
            let rows = tables.entry(table).or_default();
            match value {
                Some(value) => {
                    rows.insert(key, value);
                }
                None => {
                    rows.remove(&key);
                }
            }
        }
    }
}

impl Tables for Pending<'_> {
    fn get(&self, table: Table, key: &[u8]) -> ProviderResult<Option<Vec<u8>>> {
        match self.writes.get(&(table, key.to_vec())) {
            Some(value) => Ok(value.clone()),
            None => Tables::get(self.tables, table, key),
        }
    }

    fn scan(
        &self,
        table: Table,
        from: Bound<&[u8]>,
        to: Bound<&[u8]>,
        reverse: bool,
        limit: usize,
    ) -> ProviderResult<Vec<Entry>> {
        let mut merged: BTreeMap<Vec<u8>, Vec<u8>> = self
            .tables
            .scan(table, from, to, false, usize::MAX)?
            .into_iter()
            .collect();
        for ((written, key), value) in &self.writes {
            if *written != table || !within(key, from, to) {
                continue;
            }
            match value {
                Some(value) => {
                    merged.insert(key.clone(), value.clone());
                }
                None => {
                    merged.remove(key);
                }
            }
        }
        Ok(if reverse {
            merged.into_iter().rev().take(limit).collect()
        } else {
            merged.into_iter().take(limit).collect()
        })
    }
}

impl TablesMut for Pending<'_> {
    fn put(&mut self, table: Table, key: &[u8], value: &[u8]) -> ProviderResult<()> {
        self.writes
            .insert((table, key.to_vec()), Some(value.to_vec()));
        Ok(())
    }

    fn remove(&mut self, table: Table, key: &[u8]) -> ProviderResult<()> {
        self.writes.insert((table, key.to_vec()), None);
        Ok(())
    }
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

    /// The bytes the series of numbers take.
    #[cfg(test)]
    pub(crate) fn measure_bytes(&self) -> usize {
        self.lock().measures.values().map(Vec::len).sum()
    }

    /// Reads the pool's tables.
    fn pool<T>(&self, work: impl FnOnce(&PoolTables) -> T) -> T {
        work(&self.lock().pool)
    }

    /// Changes the pool's tables, all or nothing: the writes of a call that
    /// fails (or panics) are dropped.
    fn pool_write<T, E>(
        &self,
        work: impl FnOnce(&mut Pending<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut inner = self.lock();
        let (result, writes) = {
            let mut pending = Pending {
                tables: &inner.pool,
                writes: BTreeMap::new(),
            };
            let result = work(&mut pending);
            (result, pending.writes)
        };
        if result.is_ok() {
            Pending::apply(writes, &mut inner.pool);
        }
        result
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
    async fn record(&self, mut event: AuditEvent) -> ProviderResult<()> {
        let mut inner = self.lock();
        inner.audit_seq += 1;
        if event.id.is_empty() {
            event.id = inner.audit_seq.to_string();
        }
        if inner.audit.len() >= MEMORY_AUDIT_LIMIT {
            let refusal = inner
                .audit
                .iter()
                .position(|old| matches!(old.outcome, AuditOutcome::Refused(_)));
            match refusal {
                Some(index) => {
                    inner.audit.remove(index);
                }
                None => {
                    inner.audit.pop_front();
                }
            }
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
impl SessionStore for MemoryStore {
    async fn session(&self, id: &str) -> ProviderResult<Option<SessionRecord>> {
        Ok(self.lock().sessions.get(id).cloned())
    }

    async fn sessions(&self) -> ProviderResult<Vec<SessionRecord>> {
        Ok(self.lock().sessions.values().cloned().collect())
    }

    async fn save(&self, record: &SessionRecord, expected: Option<u64>) -> ProviderResult<bool> {
        let mut inner = self.lock();
        let stored = inner.sessions.get(&record.id).map(|stored| stored.version);
        if stored != expected {
            return Ok(false);
        }
        let mut record = record.clone();
        record.version = crate::next_version(expected);
        inner.sessions.insert(record.id.clone(), record);
        Ok(true)
    }

    async fn remove(&self, id: &str) -> ProviderResult<bool> {
        Ok(self.lock().sessions.remove(id).is_some())
    }

    async fn prune(&self, now: u64) -> ProviderResult<usize> {
        let mut inner = self.lock();
        let count = inner.sessions.len();
        inner.sessions.retain(|_, record| record.expires_at > now);
        Ok(count - inner.sessions.len())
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

#[async_trait]
// By its path: in scope, its `record` and `recent` clash with the others'.
impl paapeos_core::ports::MeasureHistory for MemoryStore {
    async fn record(&self, samples: &[(MeasureKey, f32)], at: u64) -> ProviderResult<()> {
        let mut inner = self.lock();
        for (key, value) in samples {
            let measure = series::measure_code(key.measure);
            for resolution in [Resolution::Quarter, Resolution::Day] {
                let code = series::resolution_code(resolution);
                let row = (key.thing.clone(), measure, code);
                let old = inner.measures.get(&row).map(Vec::as_slice);
                let new = old.is_none();
                let Some(ring) = series::add(old, resolution, at, *value) else {
                    continue;
                };
                // A series is a row of each resolution.
                let full = inner.measures.len() / 2 >= MEASURE_KEYS;
                if new && full && resolution == Resolution::Quarter {
                    break;
                }
                inner.measures.insert(row, ring);
            }
        }
        Ok(())
    }

    async fn recent(
        &self,
        key: &MeasureKey,
        resolution: Resolution,
        at: u64,
    ) -> ProviderResult<Vec<Option<f32>>> {
        let row = (
            key.thing.clone(),
            series::measure_code(key.measure),
            series::resolution_code(resolution),
        );
        let inner = self.lock();
        let ring = inner.measures.get(&row).map(Vec::as_slice);
        Ok(series::read(ring, resolution, at))
    }

    async fn forget_older(&self, now: u64) -> ProviderResult<usize> {
        let mut inner = self.lock();
        let days = series::resolution_code(Resolution::Day);
        let old: Vec<(String, u8)> = inner
            .measures
            .iter()
            .filter(|((_, _, resolution), ring)| *resolution == days && series::stale(ring, now))
            .map(|((thing, measure, _), _)| (thing.clone(), *measure))
            .collect();
        for (thing, measure) in &old {
            for resolution in [Resolution::Quarter, Resolution::Day] {
                let code = series::resolution_code(resolution);
                inner.measures.remove(&(thing.clone(), *measure, code));
            }
        }
        Ok(old.len())
    }
}

#[async_trait]
impl AppStore for MemoryStore {
    async fn apps(&self) -> ProviderResult<Vec<AppRecord>> {
        self.pool(platform::apps)
    }

    async fn app(&self, id: &AppId) -> ProviderResult<Option<AppRecord>> {
        let id = id.clone();
        self.pool(move |tables| platform::app(tables, &id))
    }

    async fn put_app(&self, record: AppRecord, expected: Option<u64>) -> ProviderResult<bool> {
        self.pool_write(move |tables| platform::put_app(tables, &record, expected))
    }

    async fn remove_app(&self, id: &AppId, expected: u64) -> ProviderResult<bool> {
        let id = id.clone();
        self.pool_write(move |tables| platform::remove_app(tables, &id, expected))
    }

    async fn manifests(&self, id: &AppId) -> ProviderResult<Vec<ManifestRevision>> {
        let id = id.clone();
        self.pool(move |tables| platform::manifests(tables, &id))
    }

    async fn person_salt(&self, new: [u8; 32]) -> ProviderResult<[u8; 32]> {
        self.pool_write(move |tables| platform::person_salt(tables, new))
    }
}

#[async_trait]
impl EventLog for MemoryStore {
    async fn append(&self, kind: EventKind, unix: u64, retention: u64) -> ProviderResult<Event> {
        self.pool_write(move |tables| platform::append(tables, kind, unix, retention))
    }

    async fn read(&self, after: u64, limit: usize) -> ProviderResult<EventPage> {
        self.pool(move |tables| platform::read_events(tables, after, limit))
    }

    async fn last(&self) -> ProviderResult<u64> {
        self.pool(platform::last_event)
    }
}

#[async_trait]
impl NotificationStore for MemoryStore {
    async fn subscriptions(&self, user: &str) -> ProviderResult<Vec<Topic>> {
        let user = user.to_string();
        self.pool(move |tables| platform::subscriptions(tables, &user))
    }

    async fn set_subscriptions(&self, user: &str, topics: Vec<Topic>) -> ProviderResult<()> {
        let user = user.to_string();
        self.pool_write(move |tables| platform::set_subscriptions(tables, &user, &topics))
    }

    async fn subscribers(&self) -> ProviderResult<Vec<(String, Vec<Topic>)>> {
        self.pool(platform::subscribers)
    }

    async fn deliver(&self, event: &Event, users: &[String], keep: usize) -> ProviderResult<()> {
        let (event, users) = (event.clone(), users.to_vec());
        self.pool_write(move |tables| platform::deliver(tables, &event, &users, keep))
    }

    async fn notify_one(
        &self,
        user: &str,
        kind: EventKind,
        unix: u64,
        keep: usize,
    ) -> ProviderResult<u64> {
        let user = user.to_string();
        self.pool_write(move |tables| platform::notify_one(tables, &user, kind, unix, keep))
    }

    async fn delivered(&self) -> ProviderResult<u64> {
        self.pool(platform::delivered)
    }

    async fn notifications(
        &self,
        user: &str,
        unread_only: bool,
        limit: usize,
    ) -> ProviderResult<Vec<Notification>> {
        let user = user.to_string();
        self.pool(move |tables| platform::notifications(tables, &user, unread_only, limit))
    }

    async fn unread(&self, user: &str) -> ProviderResult<u64> {
        let user = user.to_string();
        self.pool(move |tables| platform::unread(tables, &user))
    }

    async fn mark_read(&self, user: &str, id: Option<u64>) -> ProviderResult<u64> {
        let user = user.to_string();
        self.pool_write(move |tables| platform::mark_read(tables, &user, id))
    }

    async fn clear(&self, user: &str, ids: &[u64]) -> ProviderResult<u64> {
        let (user, ids) = (user.to_string(), ids.to_vec());
        self.pool_write(move |tables| platform::clear(tables, &user, &ids))
    }
}

#[async_trait]
impl MachineRegistry for MemoryStore {
    async fn machines(&self) -> ProviderResult<Vec<Machine>> {
        self.pool(records::machines)
    }

    async fn machine(&self, id: MachineId) -> ProviderResult<Option<Machine>> {
        self.pool(|tables| records::machine(tables, id))
    }

    async fn authenticate(&self, credential: &SecretHash) -> ProviderResult<Option<MachineId>> {
        self.pool(|tables| records::authenticate(tables, credential))
    }

    async fn create_enrolment(&self, enrolment: Enrolment) -> StoreResult<()> {
        self.pool_write(|tables| records::create_enrolment(tables, &enrolment))
    }

    async fn join(&self, join: Join) -> StoreResult<Joined> {
        self.pool_write(|tables| records::join(tables, join))
    }

    async fn update_machine(&self, machine: Machine, expected: u64) -> StoreResult<()> {
        self.pool_write(|tables| records::update_machine(tables, &machine, expected))
    }

    async fn remove_machine(&self, id: MachineId) -> StoreResult<Option<Machine>> {
        self.pool_write(|tables| records::remove_machine(tables, id))
    }

    async fn prune_enrolments(&self, before: u64) -> ProviderResult<usize> {
        self.pool_write(|tables| records::prune_enrolments(tables, before))
    }
}

#[async_trait]
impl TaskStore for MemoryStore {
    async fn submit(&self, submission: Submission) -> StoreResult<Submitted> {
        self.pool_write(|tables| records::submit(tables, submission))
    }

    async fn task(&self, id: TaskId) -> ProviderResult<Option<Task>> {
        self.pool(|tables| records::task(tables, id))
    }

    async fn tasks(&self, query: TaskQuery) -> ProviderResult<Vec<Task>> {
        self.pool(|tables| records::tasks(tables, query))
    }

    async fn attempts(&self, task: TaskId) -> ProviderResult<Vec<Attempt>> {
        self.pool(|tables| records::attempts(tables, task))
    }

    async fn active_attempts(&self) -> ProviderResult<Vec<Attempt>> {
        self.pool(records::active_attempts)
    }

    async fn commit(&self, changes: Changes) -> StoreResult<()> {
        self.pool_write(|tables| records::commit(tables, changes))
    }

    async fn append_log(
        &self,
        attempt: AttemptKey,
        chunk: LogChunk,
        limit_bytes: u64,
    ) -> StoreResult<bool> {
        self.pool_write(|tables| records::append_log(tables, attempt, &chunk, limit_bytes))
    }

    async fn logs(
        &self,
        task: TaskId,
        after: Option<LogCursor>,
        limit: usize,
    ) -> ProviderResult<Vec<(AttemptKey, LogChunk)>> {
        self.pool(|tables| records::logs(tables, task, after, limit))
    }
}

#[async_trait]
impl paapeos_core::study::StudyStore for MemoryStore {
    async fn decks(&self, owner: &str) -> ProviderResult<Vec<paapeos_core::study::Deck>> {
        self.pool(|tables| crate::study::decks(tables, owner))
    }

    async fn create_deck(
        &self,
        owner: &str,
        name: &str,
        now: u64,
    ) -> ProviderResult<paapeos_core::study::Deck> {
        self.pool_write(|tables| crate::study::create_deck(tables, owner, name, now))
    }

    async fn delete_deck(
        &self,
        owner: &str,
        deck: paapeos_core::study::DeckId,
    ) -> ProviderResult<bool> {
        self.pool_write(|tables| crate::study::delete_deck(tables, owner, deck))
    }

    async fn cards(
        &self,
        owner: &str,
        deck: paapeos_core::study::DeckId,
    ) -> ProviderResult<Option<Vec<paapeos_core::study::Card>>> {
        self.pool(|tables| crate::study::cards(tables, owner, deck))
    }

    async fn add_card(
        &self,
        owner: &str,
        deck: paapeos_core::study::DeckId,
        front: &str,
        back: &str,
        now: u64,
    ) -> ProviderResult<Option<paapeos_core::study::Card>> {
        self.pool_write(|tables| crate::study::add_card(tables, owner, deck, front, back, now))
    }

    async fn card(
        &self,
        owner: &str,
        card: paapeos_core::study::CardId,
    ) -> ProviderResult<Option<paapeos_core::study::Card>> {
        self.pool(|tables| crate::study::card(tables, owner, card))
    }

    async fn update_card(
        &self,
        owner: &str,
        card: paapeos_core::study::CardId,
        front: &str,
        back: &str,
    ) -> ProviderResult<Option<paapeos_core::study::Card>> {
        self.pool_write(|tables| crate::study::update_card(tables, owner, card, front, back))
    }

    async fn reschedule(
        &self,
        owner: &str,
        card: paapeos_core::study::CardId,
        schedule: paapeos_core::study::Schedule,
    ) -> ProviderResult<bool> {
        self.pool_write(|tables| crate::study::reschedule(tables, owner, card, schedule))
    }

    async fn delete_card(
        &self,
        owner: &str,
        card: paapeos_core::study::CardId,
    ) -> ProviderResult<bool> {
        self.pool_write(|tables| crate::study::delete_card(tables, owner, card))
    }
}

#[async_trait]
impl OutboxStore for MemoryStore {
    async fn enqueue(&self, new: NewMessage) -> ProviderResult<Enqueued> {
        self.pool_write(move |tables| outbox::enqueue(tables, &new))
    }

    async fn message(&self, id: MessageId) -> ProviderResult<Option<StoredMessage>> {
        self.pool(move |tables| outbox::message(tables, id))
    }

    async fn delivery(&self, id: DeliveryId) -> ProviderResult<Option<Delivery>> {
        self.pool(move |tables| outbox::delivery(tables, id))
    }

    async fn deliveries(&self, query: OutboxQuery) -> ProviderResult<Vec<Delivery>> {
        self.pool(move |tables| outbox::deliveries(tables, &query))
    }

    async fn due(&self, now: u64, limit: usize) -> ProviderResult<Vec<Delivery>> {
        self.pool(move |tables| outbox::due(tables, now, limit))
    }

    async fn in_flight(&self) -> ProviderResult<Vec<Delivery>> {
        self.pool(outbox::in_flight)
    }

    async fn update(&self, delivery: Delivery, expected: u64) -> ProviderResult<bool> {
        self.pool_write(move |tables| outbox::update(tables, delivery, expected))
    }

    async fn deliver_to_centre(
        &self,
        delivery: Delivery,
        expected: u64,
        notice: CentreNotice,
    ) -> ProviderResult<bool> {
        self.pool_write(move |tables| {
            outbox::deliver_to_centre(tables, delivery, expected, &notice)
        })
    }

    async fn merge_digest(&self, merge: DigestMerge) -> ProviderResult<Option<Enqueued>> {
        self.pool_write(move |tables| outbox::merge_digest(tables, &merge))
    }

    async fn sent_since(
        &self,
        channel: &str,
        address: &str,
        since: u64,
    ) -> ProviderResult<Vec<u64>> {
        let (channel, address) = (channel.to_string(), address.to_string());
        self.pool(move |tables| outbox::sent_since(tables, &channel, &address, since))
    }

    async fn channel_stats(&self, channel: &str) -> ProviderResult<ChannelStats> {
        let channel = channel.to_string();
        self.pool(move |tables| outbox::stats(tables, &channel))
    }

    async fn prune(&self, before: u64, limit: usize) -> ProviderResult<usize> {
        self.pool_write(move |tables| outbox::prune(tables, before, limit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract;
    use crate::pool::contract as pool;
    use paapeos_core::model::AuditOutcome;
    use std::sync::Arc;

    #[tokio::test]
    async fn prunes_only_what_settled_long_ago() {
        crate::comms::contract::prune(&MemoryStore::default()).await;
    }

    #[tokio::test]
    async fn keeps_an_outbox() {
        let store = MemoryStore::default();
        crate::comms::contract::outbox(&store, &store).await;
    }

    #[tokio::test]
    async fn keeps_each_persons_study_decks_apart() {
        crate::study::contract::study(&MemoryStore::default()).await;
    }

    #[tokio::test]
    async fn keeps_state() {
        contract::state(&MemoryStore::default()).await;
    }

    #[tokio::test]
    async fn keeps_installed_apps_and_their_manifests() {
        crate::platform::contract::apps(&MemoryStore::default()).await;
    }

    #[tokio::test]
    async fn keeps_a_bounded_event_log() {
        crate::platform::contract::events(&MemoryStore::default()).await;
    }

    #[tokio::test]
    async fn an_append_does_not_grow_with_the_log() {
        use paapeos_core::events::EventKind;
        use paapeos_core::ports::EventLog;
        let store = MemoryStore::default();
        let started = std::time::Instant::now();
        for n in 0..30_000 {
            let kind = EventKind::TaskFinished {
                task: n,
                state: "succeeded".into(),
            };
            store.append(kind, n, 10_000).await.unwrap();
        }
        // Each append used to scan and copy the whole log while holding
        // the store's lock: this took minutes.
        assert!(
            started.elapsed() < std::time::Duration::from_secs(30),
            "{:?}",
            started.elapsed()
        );
        let page = store.read(0, 10).await.unwrap();
        assert_eq!((page.events[0].seq, page.missed), (20_001, 20_000));
        assert_eq!(store.last().await.unwrap(), 30_000);
    }

    #[tokio::test]
    async fn delivers_notifications_once() {
        let store = MemoryStore::default();
        crate::platform::contract::notifications(&store, &store).await;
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
    async fn keeps_sessions_and_refuses_stale_writes() {
        contract::sessions(&MemoryStore::default()).await;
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

    #[tokio::test]
    async fn spends_enrolment_tokens_once() {
        pool::enrolment_tokens(&MemoryStore::default()).await;
    }

    #[tokio::test]
    async fn keeps_one_machine_per_physical_identity() {
        pool::second_enrolment_of_the_same_identity(&MemoryStore::default()).await;
    }

    #[tokio::test]
    async fn compares_machine_versions() {
        pool::machines_compare_versions(&MemoryStore::default()).await;
    }

    #[tokio::test]
    async fn replays_idempotency_keys() {
        pool::idempotency_key_replay(&MemoryStore::default()).await;
    }

    #[tokio::test]
    async fn commits_all_or_nothing() {
        pool::commits_are_all_or_nothing(&MemoryStore::default()).await;
    }

    #[tokio::test]
    async fn lists_tasks_and_attempts() {
        pool::tasks_and_attempts_are_listed(&MemoryStore::default()).await;
    }

    #[tokio::test]
    async fn bounds_task_logs() {
        pool::logs_are_bounded(&MemoryStore::default()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn acceptance_a2_double_booking() {
        pool::acceptance_a2_double_booking(Arc::new(MemoryStore::default())).await;
    }

    #[tokio::test]
    async fn a_failed_call_leaves_the_pool_as_it_was() {
        let store = MemoryStore::default();
        let result: Result<(), String> = store.pool_write(|tables| {
            tables.put(Table::Meta, b"x", b"1").unwrap();
            assert_eq!(
                Tables::get(tables, Table::Meta, b"x").unwrap(),
                Some(b"1".to_vec()),
                "a call reads its own writes"
            );
            Err("no".into())
        });
        assert!(result.is_err());
        assert_eq!(
            store
                .pool(|tables| Tables::get(tables, Table::Meta, b"x"))
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn refusals_never_push_out_real_events_while_a_refusal_is_left() {
        let store = MemoryStore::default();
        for outcome in [
            AuditOutcome::Requested,
            AuditOutcome::Succeeded,
            AuditOutcome::Failed("HTTP 500".into()),
        ] {
            AuditLog::record(&store, contract::event("phone", outcome))
                .await
                .unwrap();
        }
        // A viewer floods the log with refused attempts.
        for _ in 0..MEMORY_AUDIT_LIMIT * 2 {
            AuditLog::record(
                &store,
                contract::event("tv", AuditOutcome::Refused("not an operator".into())),
            )
            .await
            .unwrap();
        }
        let all = store.recent(usize::MAX).await.unwrap();
        assert_eq!(all.len(), MEMORY_AUDIT_LIMIT);
        let kept: Vec<&str> = all
            .iter()
            .filter(|event| event.actor == "phone")
            .map(|event| event.outcome.slug())
            .collect();
        assert_eq!(kept, vec!["failed", "succeeded", "requested"]);
    }
}
