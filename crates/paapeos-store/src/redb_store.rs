//! Everything in one redb file: what runs when `[state] path` is set.
//!
//! Five tables, plus the pool's (see the `pool` module):
//!
//! | Table | Key | Value |
//! |---|---|---|
//! | `state` | key text | the caller's bytes |
//! | `audit` | sequence number, from 1 | the event as JSON |
//! | `sessions` | session id | the session as JSON: digests, never a secret |
//! | `health` | (service id, unix seconds) | health as one byte |
//! | `measures` | (thing, measure, resolution) | a ring of means (see the `series` module) |
//!
//! Opening a file creates the tables it lacks, so a file written by an
//! earlier release keeps everything it had and gains what is new: a file of
//! 0.9.0 gains `sessions` and the pool's tables, one of 0.9.1 the pool's.
//! A session that cannot be read back is never accepted, and the next prune
//! removes it.
//!
//! redb calls block, so every call runs on tokio's blocking pool.

use crate::comms as outbox;
use crate::platform;
use crate::pool::{self as records, inverted, Entry, Table, Tables, TablesMut};
use crate::{health_code, health_from, series, store_error};
use paapeos_core::apps::{AppId, AppRecord, ManifestRevision};
use paapeos_core::async_trait;
use paapeos_core::comms::{
    CentreNotice, ChannelStats, Delivery, DeliveryId, DigestMerge, Enqueued, MessageId, NewMessage,
    OutboxQuery, StoredMessage,
};
use paapeos_core::events::{Event, EventKind, EventPage, Notification, Topic};
use paapeos_core::model::{time, AuditEvent, Health, HealthSample};
use paapeos_core::pool::{
    Attempt, AttemptKey, Changes, Enrolment, Join, Joined, LogChunk, LogCursor, Machine, MachineId,
    SecretHash, StoreResult, Submission, Submitted, Task, TaskId, TaskQuery,
};
use paapeos_core::ports::OutboxStore;
use paapeos_core::ports::{AppStore, EventLog, NotificationStore};
use paapeos_core::ports::{
    AuditLog, HealthHistory, MachineRegistry, MeasureKey, ProviderError, ProviderResult,
    Resolution, SessionStore, StateStore, TaskStore, MEASURE_KEYS,
};
use paapeos_core::session::SessionRecord;
use redb::{
    Database, ReadTransaction, ReadableDatabase, ReadableTable, ReadableTableMetadata,
    TableDefinition, WriteTransaction,
};
use std::ops::Bound;
use std::path::Path;
use std::sync::Arc;

const STATE: TableDefinition<&str, &[u8]> = TableDefinition::new("state");
const AUDIT: TableDefinition<u64, &[u8]> = TableDefinition::new("audit");
const HEALTH: TableDefinition<(&str, u64), u8> = TableDefinition::new("health");
const MEASURES: TableDefinition<(&str, u8, u8), &[u8]> = TableDefinition::new("measures");
const SESSIONS: TableDefinition<&str, &[u8]> = TableDefinition::new("sessions");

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
            write.open_table(MEASURES).map_err(store_error)?;
            write.open_table(SESSIONS).map_err(store_error)?;
            for table in Table::ALL {
                write.open_table(definition(table)).map_err(store_error)?;
            }
            records::prepare(&mut Writing(&write))?;
        }
        write.commit().map_err(store_error)?;
        Ok(RedbStore { db: Arc::new(db) })
    }

    /// Reads the pool's tables on the blocking pool, in one read
    /// transaction.
    async fn pool<T, F>(&self, work: F) -> ProviderResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&Reading<'_>) -> ProviderResult<T> + Send + 'static,
    {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let read = db.begin_read().map_err(store_error)?;
            work(&Reading(&read))
        })
        .await
        .map_err(store_error)?
    }

    /// Changes the pool's tables on the blocking pool, in one write
    /// transaction that is committed only when `work` succeeds.
    async fn pool_write<T, E, F>(&self, work: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<ProviderError> + Send + 'static,
        F: FnOnce(&mut Writing<'_>) -> Result<T, E> + Send + 'static,
    {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let write = db.begin_write().map_err(store_error)?;
            let result = work(&mut Writing(&write));
            match result {
                Ok(value) => {
                    write.commit().map_err(store_error)?;
                    Ok(value)
                }
                Err(error) => {
                    write.abort().map_err(store_error)?;
                    Err(error)
                }
            }
        })
        .await
        .map_err(|error| E::from(store_error(error)))?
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

    /// The bytes the series of numbers take.
    #[cfg(test)]
    pub(crate) fn measure_bytes(&self) -> usize {
        let read = self.db.begin_read().unwrap();
        let table = read.open_table(MEASURES).unwrap();
        let rows = table.iter().unwrap();
        rows.map(|row| row.unwrap().1.value().len()).sum()
    }
}

/// See [`crate::peek`].
pub(crate) fn peek(path: &Path, key: &str) -> ProviderResult<Option<Vec<u8>>> {
    let read = || -> Result<Option<Vec<u8>>, redb::Error> {
        let read = redb::ReadOnlyDatabase::open(path)?.begin_read()?;
        let table = match read.open_table(STATE) {
            Err(redb::TableError::TableDoesNotExist(_)) => return Ok(None),
            table => table?,
        };
        let value = table.get(key)?.map(|value| value.value().to_vec());
        Ok(value)
    };
    read()
        .map_err(|error| ProviderError::Invalid(format!("state store {}: {error}", path.display())))
}

/// A pool table in the file: bytes to bytes.
fn definition(table: Table) -> TableDefinition<'static, &'static [u8], &'static [u8]> {
    TableDefinition::new(table.name())
}

/// The entries of `range`, in order or reversed, at most `limit`.
fn collect(
    range: redb::Range<'_, &'static [u8], &'static [u8]>,
    reverse: bool,
    limit: usize,
) -> ProviderResult<Vec<Entry>> {
    let rows: Box<dyn Iterator<Item = _>> = if reverse {
        Box::new(range.rev())
    } else {
        Box::new(range)
    };
    let mut entries = Vec::new();
    for row in rows.take(limit) {
        let (key, value) = row.map_err(store_error)?;
        entries.push((key.value().to_vec(), value.value().to_vec()));
    }
    Ok(entries)
}

fn get_in(
    table: &impl ReadableTable<&'static [u8], &'static [u8]>,
    key: &[u8],
) -> ProviderResult<Option<Vec<u8>>> {
    Ok(table
        .get(key)
        .map_err(store_error)?
        .map(|value| value.value().to_vec()))
}

/// The pool's tables in a read transaction.
struct Reading<'a>(&'a ReadTransaction);

impl Tables for Reading<'_> {
    fn get(&self, table: Table, key: &[u8]) -> ProviderResult<Option<Vec<u8>>> {
        get_in(
            &self.0.open_table(definition(table)).map_err(store_error)?,
            key,
        )
    }

    fn scan(
        &self,
        table: Table,
        from: Bound<&[u8]>,
        to: Bound<&[u8]>,
        reverse: bool,
        limit: usize,
    ) -> ProviderResult<Vec<Entry>> {
        if inverted(from, to) {
            return Ok(Vec::new());
        }
        let opened = self.0.open_table(definition(table)).map_err(store_error)?;
        let range = opened.range((from, to)).map_err(store_error)?;
        collect(range, reverse, limit)
    }
}

/// The pool's tables in a write transaction.
struct Writing<'a>(&'a WriteTransaction);

impl Tables for Writing<'_> {
    fn get(&self, table: Table, key: &[u8]) -> ProviderResult<Option<Vec<u8>>> {
        get_in(
            &self.0.open_table(definition(table)).map_err(store_error)?,
            key,
        )
    }

    fn scan(
        &self,
        table: Table,
        from: Bound<&[u8]>,
        to: Bound<&[u8]>,
        reverse: bool,
        limit: usize,
    ) -> ProviderResult<Vec<Entry>> {
        if inverted(from, to) {
            return Ok(Vec::new());
        }
        let opened = self.0.open_table(definition(table)).map_err(store_error)?;
        let range = opened.range((from, to)).map_err(store_error)?;
        collect(range, reverse, limit)
    }
}

impl TablesMut for Writing<'_> {
    fn put(&mut self, table: Table, key: &[u8], value: &[u8]) -> ProviderResult<()> {
        self.0
            .open_table(definition(table))
            .map_err(store_error)?
            .insert(key, value)
            .map_err(store_error)?;
        Ok(())
    }

    fn remove(&mut self, table: Table, key: &[u8]) -> ProviderResult<()> {
        self.0
            .open_table(definition(table))
            .map_err(store_error)?
            .remove(key)
            .map_err(store_error)?;
        Ok(())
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
        let needs_id = event.id.is_empty();
        let mut value = serde_json::to_value(&event).map_err(store_error)?;
        self.blocking(move |db| {
            let write = db.begin_write()?;
            {
                let mut table = write.open_table(AUDIT)?;
                let next = table.last()?.map_or(1, |(key, _)| key.value() + 1);
                if let (true, Some(fields)) = (needs_id, value.as_object_mut()) {
                    // The row's key: ids grow with time, like the rows.
                    fields.insert("id".into(), next.to_string().into());
                }
                table.insert(next, value.to_string().as_bytes())?;
            }
            write.commit()?;
            Ok(())
        })
        .await
    }

    async fn recent(&self, limit: usize) -> ProviderResult<Vec<AuditEvent>> {
        let rows: Vec<(u64, Vec<u8>)> = self
            .blocking(move |db| {
                let read = db.begin_read()?;
                let table = read.open_table(AUDIT)?;
                let mut rows = Vec::new();
                for entry in table.iter()?.rev().take(limit) {
                    let (key, value) = entry?;
                    rows.push((key.value(), value.value().to_vec()));
                }
                Ok(rows)
            })
            .await?;
        rows.iter()
            .map(|(key, row)| {
                let mut event: AuditEvent = serde_json::from_slice(row).map_err(|error| {
                    ProviderError::Invalid(format!("state store: audit: {error}"))
                })?;
                if event.id.is_empty() {
                    // Written before events had ids: the row's key is one.
                    event.id = key.to_string();
                }
                Ok(event)
            })
            .collect()
    }
}

/// Where a session that identifies nobody keeps its limit in the state file.
const KEPT_UNTIL: &str = "kept_until";

/// `record` as the state file keeps it. One that was signed out, or whose
/// approval was undone, says `expires_at` 0 and its limit apart: a server of
/// before 0.16, which reads neither of the two, finds it over, and does not
/// sign its device in again when that version is put back.
fn write_session(record: &SessionRecord) -> serde_json::Result<Vec<u8>> {
    let mut stored = serde_json::to_value(record)?;
    if record.locked_at.is_some() || record.undone {
        stored[KEPT_UNTIL] = record.expires_at.into();
        stored["expires_at"] = 0.into();
    }
    serde_json::to_vec(&stored)
}

fn session_in(bytes: &[u8]) -> serde_json::Result<SessionRecord> {
    let mut stored: serde_json::Value = serde_json::from_slice(bytes)?;
    if let Some(until) = stored.get(KEPT_UNTIL).cloned() {
        stored["expires_at"] = until;
    }
    serde_json::from_value(stored)
}

fn read_session(bytes: &[u8]) -> ProviderResult<SessionRecord> {
    session_in(bytes)
        .map_err(|error| ProviderError::Invalid(format!("state store: session: {error}")))
}

#[async_trait]
impl SessionStore for RedbStore {
    async fn session(&self, id: &str) -> ProviderResult<Option<SessionRecord>> {
        let id = id.to_string();
        let row: Option<Vec<u8>> = self
            .blocking(move |db| {
                let read = db.begin_read()?;
                let table = read.open_table(SESSIONS)?;
                let row = table.get(id.as_str())?.map(|value| value.value().to_vec());
                Ok(row)
            })
            .await?;
        row.as_deref().map(read_session).transpose()
    }

    async fn sessions(&self) -> ProviderResult<Vec<SessionRecord>> {
        let rows: Vec<Vec<u8>> = self
            .blocking(move |db| {
                let read = db.begin_read()?;
                let table = read.open_table(SESSIONS)?;
                let mut rows = Vec::new();
                for entry in table.iter()? {
                    let (_, value) = entry?;
                    rows.push(value.value().to_vec());
                }
                Ok(rows)
            })
            .await?;
        rows.iter().map(|row| read_session(row)).collect()
    }

    async fn save(&self, record: &SessionRecord, expected: Option<u64>) -> ProviderResult<bool> {
        let mut record = record.clone();
        record.version = crate::next_version(expected);
        let json = write_session(&record).map_err(store_error)?;
        let id = record.id;
        self.blocking(move |db| {
            let write = db.begin_write()?;
            let saved;
            {
                let mut table = write.open_table(SESSIONS)?;
                let stored = table.get(id.as_str())?.map(|value| {
                    session_in(value.value()).map_or(None, |record| Some(record.version))
                });
                // A row that cannot be read has no version a writer could
                // have read, so no write replaces it.
                saved = match (stored, expected) {
                    (None, None) => true,
                    (Some(Some(version)), Some(expected)) => version == expected,
                    _ => false,
                };
                if saved {
                    table.insert(id.as_str(), json.as_slice())?;
                }
            }
            write.commit()?;
            Ok(saved)
        })
        .await
    }

    async fn remove(&self, id: &str) -> ProviderResult<bool> {
        let id = id.to_string();
        self.blocking(move |db| {
            let write = db.begin_write()?;
            let removed;
            {
                let mut table = write.open_table(SESSIONS)?;
                removed = table.remove(id.as_str())?.is_some();
            }
            write.commit()?;
            Ok(removed)
        })
        .await
    }

    async fn prune(&self, now: u64) -> ProviderResult<usize> {
        self.blocking(move |db| {
            let write = db.begin_write()?;
            let removed;
            {
                let mut table = write.open_table(SESSIONS)?;
                let count = table.len()?;
                table.retain(|_, value| {
                    session_in(value).is_ok_and(|record| record.expires_at > now)
                })?;
                removed = count - table.len()?;
            }
            write.commit()?;
            Ok(usize::try_from(removed).unwrap_or(usize::MAX))
        })
        .await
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

#[async_trait]
// By its path: in scope, its `record` and `recent` clash with the others'.
impl paapeos_core::ports::MeasureHistory for RedbStore {
    async fn record(&self, samples: &[(MeasureKey, f32)], at: u64) -> ProviderResult<()> {
        if samples.is_empty() {
            return Ok(());
        }
        let samples = samples.to_vec();
        self.blocking(move |db| {
            let mut write = db.begin_write()?;
            // Not flushed to disk on its own, which is what would cost: the
            // next commit that is (the health samples of the next round) takes
            // these with it, and so does closing the file. A crash loses the
            // last readings, which are one of many in their slots.
            write.set_durability(redb::Durability::None)?;
            {
                let mut table = write.open_table(MEASURES)?;
                // A series is a row of each resolution.
                let mut kept = usize::try_from(table.len()?).unwrap_or(usize::MAX) / 2;
                for (key, value) in &samples {
                    let (thing, measure) = (key.thing.as_str(), series::measure_code(key.measure));
                    for resolution in [Resolution::Quarter, Resolution::Day] {
                        let row = (thing, measure, series::resolution_code(resolution));
                        let (ring, new) = {
                            let old = table.get(row)?;
                            let ring = old.as_ref().map(redb::AccessGuard::value);
                            (series::add(ring, resolution, at, *value), old.is_none())
                        };
                        let Some(ring) = ring else {
                            continue;
                        };
                        if new && resolution == Resolution::Quarter {
                            if kept >= MEASURE_KEYS {
                                break;
                            }
                            kept += 1;
                        }
                        table.insert(row, ring.as_slice())?;
                    }
                }
            }
            write.commit()?;
            Ok(())
        })
        .await
    }

    async fn recent(
        &self,
        key: &MeasureKey,
        resolution: Resolution,
        at: u64,
    ) -> ProviderResult<Vec<Option<f32>>> {
        let key = key.clone();
        self.blocking(move |db| {
            let read = db.begin_read()?;
            let table = read.open_table(MEASURES)?;
            let row = table.get((
                key.thing.as_str(),
                series::measure_code(key.measure),
                series::resolution_code(resolution),
            ))?;
            let ring = row.as_ref().map(redb::AccessGuard::value);
            Ok(series::read(ring, resolution, at))
        })
        .await
    }

    async fn forget_older(&self, now: u64) -> ProviderResult<usize> {
        self.blocking(move |db| {
            let days = series::resolution_code(Resolution::Day);
            let mut old = Vec::new();
            {
                let read = db.begin_read()?;
                for entry in read.open_table(MEASURES)?.iter()? {
                    let (row, ring) = entry?;
                    let (thing, measure, resolution) = row.value();
                    if resolution == days && series::stale(ring.value(), now) {
                        old.push((thing.to_string(), measure));
                    }
                }
            }
            // Most times nothing is old, and then nothing is written.
            if old.is_empty() {
                return Ok(0);
            }
            let write = db.begin_write()?;
            {
                let mut table = write.open_table(MEASURES)?;
                for (thing, measure) in &old {
                    for resolution in [Resolution::Quarter, Resolution::Day] {
                        let code = series::resolution_code(resolution);
                        table.remove((thing.as_str(), *measure, code))?;
                    }
                }
            }
            write.commit()?;
            Ok(old.len())
        })
        .await
    }
}

#[async_trait]
impl AppStore for RedbStore {
    async fn apps(&self) -> ProviderResult<Vec<AppRecord>> {
        self.pool(|tables| platform::apps(tables)).await
    }

    async fn app(&self, id: &AppId) -> ProviderResult<Option<AppRecord>> {
        let id = id.clone();
        self.pool(move |tables| platform::app(tables, &id)).await
    }

    async fn put_app(&self, record: AppRecord, expected: Option<u64>) -> ProviderResult<bool> {
        self.pool_write(move |tables| platform::put_app(tables, &record, expected))
            .await
    }

    async fn remove_app(&self, id: &AppId, expected: u64) -> ProviderResult<bool> {
        let id = id.clone();
        self.pool_write(move |tables| platform::remove_app(tables, &id, expected))
            .await
    }

    async fn manifests(&self, id: &AppId) -> ProviderResult<Vec<ManifestRevision>> {
        let id = id.clone();
        self.pool(move |tables| platform::manifests(tables, &id))
            .await
    }

    async fn person_salt(&self, new: [u8; 32]) -> ProviderResult<[u8; 32]> {
        self.pool_write(move |tables| platform::person_salt(tables, new))
            .await
    }
}

#[async_trait]
impl EventLog for RedbStore {
    async fn append(&self, kind: EventKind, unix: u64, retention: u64) -> ProviderResult<Event> {
        self.pool_write(move |tables| platform::append(tables, kind, unix, retention))
            .await
    }

    async fn read(&self, after: u64, limit: usize) -> ProviderResult<EventPage> {
        self.pool(move |tables| platform::read_events(tables, after, limit))
            .await
    }

    async fn last(&self) -> ProviderResult<u64> {
        self.pool(|tables| platform::last_event(tables)).await
    }
}

#[async_trait]
impl NotificationStore for RedbStore {
    async fn subscriptions(&self, user: &str) -> ProviderResult<Vec<Topic>> {
        let user = user.to_string();
        self.pool(move |tables| platform::subscriptions(tables, &user))
            .await
    }

    async fn set_subscriptions(&self, user: &str, topics: Vec<Topic>) -> ProviderResult<()> {
        let user = user.to_string();
        self.pool_write(move |tables| platform::set_subscriptions(tables, &user, &topics))
            .await
    }

    async fn subscribers(&self) -> ProviderResult<Vec<(String, Vec<Topic>)>> {
        self.pool(|tables| platform::subscribers(tables)).await
    }

    async fn deliver(&self, event: &Event, users: &[String], keep: usize) -> ProviderResult<()> {
        let (event, users) = (event.clone(), users.to_vec());
        self.pool_write(move |tables| platform::deliver(tables, &event, &users, keep))
            .await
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
            .await
    }

    async fn delivered(&self) -> ProviderResult<u64> {
        self.pool(|tables| platform::delivered(tables)).await
    }

    async fn notifications(
        &self,
        user: &str,
        unread_only: bool,
        limit: usize,
    ) -> ProviderResult<Vec<Notification>> {
        let user = user.to_string();
        self.pool(move |tables| platform::notifications(tables, &user, unread_only, limit))
            .await
    }

    async fn unread(&self, user: &str) -> ProviderResult<u64> {
        let user = user.to_string();
        self.pool(move |tables| platform::unread(tables, &user))
            .await
    }

    async fn mark_read(&self, user: &str, id: Option<u64>) -> ProviderResult<u64> {
        let user = user.to_string();
        self.pool_write(move |tables| platform::mark_read(tables, &user, id))
            .await
    }

    async fn clear(&self, user: &str, ids: &[u64]) -> ProviderResult<u64> {
        let (user, ids) = (user.to_string(), ids.to_vec());
        self.pool_write(move |tables| platform::clear(tables, &user, &ids))
            .await
    }
}

#[async_trait]
impl MachineRegistry for RedbStore {
    async fn machines(&self) -> ProviderResult<Vec<Machine>> {
        self.pool(|tables| records::machines(tables)).await
    }

    async fn machine(&self, id: MachineId) -> ProviderResult<Option<Machine>> {
        self.pool(move |tables| records::machine(tables, id)).await
    }

    async fn authenticate(&self, credential: &SecretHash) -> ProviderResult<Option<MachineId>> {
        let credential = *credential;
        self.pool(move |tables| records::authenticate(tables, &credential))
            .await
    }

    async fn create_enrolment(&self, enrolment: Enrolment) -> StoreResult<()> {
        self.pool_write(move |tables| records::create_enrolment(tables, &enrolment))
            .await
    }

    async fn join(&self, join: Join) -> StoreResult<Joined> {
        self.pool_write(move |tables| records::join(tables, join))
            .await
    }

    async fn update_machine(&self, machine: Machine, expected: u64) -> StoreResult<()> {
        self.pool_write(move |tables| records::update_machine(tables, &machine, expected))
            .await
    }

    async fn remove_machine(&self, id: MachineId) -> StoreResult<Option<Machine>> {
        self.pool_write(move |tables| records::remove_machine(tables, id))
            .await
    }

    async fn prune_enrolments(&self, before: u64) -> ProviderResult<usize> {
        self.pool_write(move |tables| records::prune_enrolments(tables, before))
            .await
    }
}

#[async_trait]
impl TaskStore for RedbStore {
    async fn submit(&self, submission: Submission) -> StoreResult<Submitted> {
        self.pool_write(move |tables| records::submit(tables, submission))
            .await
    }

    async fn task(&self, id: TaskId) -> ProviderResult<Option<Task>> {
        self.pool(move |tables| records::task(tables, id)).await
    }

    async fn tasks(&self, query: TaskQuery) -> ProviderResult<Vec<Task>> {
        self.pool(move |tables| records::tasks(tables, query)).await
    }

    async fn attempts(&self, task: TaskId) -> ProviderResult<Vec<Attempt>> {
        self.pool(move |tables| records::attempts(tables, task))
            .await
    }

    async fn active_attempts(&self) -> ProviderResult<Vec<Attempt>> {
        self.pool(|tables| records::active_attempts(tables)).await
    }

    async fn commit(&self, changes: Changes) -> StoreResult<()> {
        self.pool_write(move |tables| records::commit(tables, changes))
            .await
    }

    async fn append_log(
        &self,
        attempt: AttemptKey,
        chunk: LogChunk,
        limit_bytes: u64,
    ) -> StoreResult<bool> {
        self.pool_write(move |tables| records::append_log(tables, attempt, &chunk, limit_bytes))
            .await
    }

    async fn logs(
        &self,
        task: TaskId,
        after: Option<LogCursor>,
        limit: usize,
    ) -> ProviderResult<Vec<(AttemptKey, LogChunk)>> {
        self.pool(move |tables| records::logs(tables, task, after, limit))
            .await
    }
}

#[async_trait]
impl paapeos_core::study::StudyStore for RedbStore {
    async fn decks(&self, owner: &str) -> ProviderResult<Vec<paapeos_core::study::Deck>> {
        let owner = owner.to_string();
        self.pool(move |tables| crate::study::decks(tables, &owner))
            .await
    }

    async fn create_deck(
        &self,
        owner: &str,
        name: &str,
        now: u64,
    ) -> ProviderResult<paapeos_core::study::Deck> {
        let (owner, name) = (owner.to_string(), name.to_string());
        self.pool_write(move |tables| crate::study::create_deck(tables, &owner, &name, now))
            .await
    }

    async fn delete_deck(
        &self,
        owner: &str,
        deck: paapeos_core::study::DeckId,
    ) -> ProviderResult<bool> {
        let owner = owner.to_string();
        self.pool_write(move |tables| crate::study::delete_deck(tables, &owner, deck))
            .await
    }

    async fn cards(
        &self,
        owner: &str,
        deck: paapeos_core::study::DeckId,
    ) -> ProviderResult<Option<Vec<paapeos_core::study::Card>>> {
        let owner = owner.to_string();
        self.pool(move |tables| crate::study::cards(tables, &owner, deck))
            .await
    }

    async fn add_card(
        &self,
        owner: &str,
        deck: paapeos_core::study::DeckId,
        front: &str,
        back: &str,
        now: u64,
    ) -> ProviderResult<Option<paapeos_core::study::Card>> {
        let (owner, front, back) = (owner.to_string(), front.to_string(), back.to_string());
        self.pool_write(move |tables| {
            crate::study::add_card(tables, &owner, deck, &front, &back, now)
        })
        .await
    }

    async fn card(
        &self,
        owner: &str,
        card: paapeos_core::study::CardId,
    ) -> ProviderResult<Option<paapeos_core::study::Card>> {
        let owner = owner.to_string();
        self.pool(move |tables| crate::study::card(tables, &owner, card))
            .await
    }

    async fn update_card(
        &self,
        owner: &str,
        card: paapeos_core::study::CardId,
        front: &str,
        back: &str,
    ) -> ProviderResult<Option<paapeos_core::study::Card>> {
        let (owner, front, back) = (owner.to_string(), front.to_string(), back.to_string());
        self.pool_write(move |tables| {
            crate::study::update_card(tables, &owner, card, &front, &back)
        })
        .await
    }

    async fn reschedule(
        &self,
        owner: &str,
        card: paapeos_core::study::CardId,
        schedule: paapeos_core::study::Schedule,
    ) -> ProviderResult<bool> {
        let owner = owner.to_string();
        self.pool_write(move |tables| crate::study::reschedule(tables, &owner, card, schedule))
            .await
    }

    async fn delete_card(
        &self,
        owner: &str,
        card: paapeos_core::study::CardId,
    ) -> ProviderResult<bool> {
        let owner = owner.to_string();
        self.pool_write(move |tables| crate::study::delete_card(tables, &owner, card))
            .await
    }
}

#[async_trait]
impl OutboxStore for RedbStore {
    async fn enqueue(&self, new: NewMessage) -> ProviderResult<Enqueued> {
        self.pool_write(move |tables| outbox::enqueue(tables, &new))
            .await
    }

    async fn message(&self, id: MessageId) -> ProviderResult<Option<StoredMessage>> {
        self.pool(move |tables| outbox::message(tables, id)).await
    }

    async fn delivery(&self, id: DeliveryId) -> ProviderResult<Option<Delivery>> {
        self.pool(move |tables| outbox::delivery(tables, id)).await
    }

    async fn deliveries(&self, query: OutboxQuery) -> ProviderResult<Vec<Delivery>> {
        self.pool(move |tables| outbox::deliveries(tables, &query))
            .await
    }

    async fn due(&self, now: u64, limit: usize) -> ProviderResult<Vec<Delivery>> {
        self.pool(move |tables| outbox::due(tables, now, limit))
            .await
    }

    async fn in_flight(&self) -> ProviderResult<Vec<Delivery>> {
        self.pool(|tables| outbox::in_flight(tables)).await
    }

    async fn update(&self, delivery: Delivery, expected: u64) -> ProviderResult<bool> {
        self.pool_write(move |tables| outbox::update(tables, delivery, expected))
            .await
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
        .await
    }

    async fn merge_digest(&self, merge: DigestMerge) -> ProviderResult<Option<Enqueued>> {
        self.pool_write(move |tables| outbox::merge_digest(tables, &merge))
            .await
    }

    async fn sent_since(
        &self,
        channel: &str,
        address: &str,
        since: u64,
    ) -> ProviderResult<Vec<u64>> {
        let (channel, address) = (channel.to_string(), address.to_string());
        self.pool(move |tables| outbox::sent_since(tables, &channel, &address, since))
            .await
    }

    async fn channel_stats(&self, channel: &str) -> ProviderResult<ChannelStats> {
        let channel = channel.to_string();
        self.pool(move |tables| outbox::stats(tables, &channel))
            .await
    }

    async fn prune(&self, before: u64, limit: usize) -> ProviderResult<usize> {
        self.pool_write(move |tables| outbox::prune(tables, before, limit))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract;
    use crate::pool::contract::{self as pool, NOW};
    use paapeos_core::model::AuditOutcome;
    use paapeos_core::pool::{lifecycle, AttemptState, Outcome, TaskState, Timing};

    /// A file in a fresh directory under the system's temporary directory,
    /// removed when dropped.
    struct TempFile(
        std::path::PathBuf,
        #[expect(dead_code, reason = "removed when dropped")] tempfile::TempDir,
    );

    impl TempFile {
        fn new(name: &str) -> TempFile {
            let guard = tempfile::TempDir::with_prefix(format!("paapeos-store-{name}-")).unwrap();
            let dir = guard.path().join("d");
            std::fs::create_dir_all(&dir).unwrap();
            TempFile(dir.join("state.redb"), guard)
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn prunes_only_what_settled_long_ago() {
        let file = TempFile::new("outbox-prune");
        let store = RedbStore::open(&file.0).unwrap();
        crate::comms::contract::prune(&store).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn keeps_an_outbox() {
        let file = TempFile::new("outbox");
        let store = RedbStore::open(&file.0).unwrap();
        crate::comms::contract::outbox(&store, &store).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn the_outbox_survives_a_reopen() {
        use paapeos_core::comms::{DeliveryState, OutboxQuery};
        let file = TempFile::new("outbox-reopen");
        let (enqueued, sending) = {
            let store = RedbStore::open(&file.0).unwrap();
            let enqueued = OutboxStore::enqueue(
                &store,
                crate::comms::contract::new(
                    Some("k"),
                    100,
                    &[
                        ("mail", DeliveryState::Pending),
                        ("inbox", DeliveryState::Pending),
                    ],
                ),
            )
            .await
            .unwrap();
            let mail = OutboxStore::delivery(&store, enqueued.deliveries[0])
                .await
                .unwrap()
                .unwrap();
            let sending = paapeos_core::comms::Delivery {
                state: DeliveryState::Sending,
                attempts: 1,
                ..mail.clone()
            };
            assert!(OutboxStore::update(&store, sending, mail.version)
                .await
                .unwrap());
            (enqueued, mail.id)
        };
        let store = RedbStore::open(&file.0).unwrap();
        assert_eq!(OutboxStore::in_flight(&store).await.unwrap()[0].id, sending);
        assert_eq!(OutboxStore::due(&store, 100, 10).await.unwrap().len(), 1);
        let all = OutboxStore::deliveries(
            &store,
            OutboxQuery {
                state: None,
                before: None,
                limit: 10,
            },
        )
        .await
        .unwrap();
        assert_eq!(all.len(), 2);
        let again = OutboxStore::enqueue(
            &store,
            crate::comms::contract::new(Some("k"), 150, &[("mail", DeliveryState::Pending)]),
        )
        .await
        .unwrap();
        assert!(again.duplicate, "deduplication survives a restart");
        assert_eq!(again.message, enqueued.message);
        let next = OutboxStore::enqueue(&store, crate::comms::contract::new(None, 150, &[]))
            .await
            .unwrap();
        assert!(next.message > enqueued.message, "numbers are never reused");
    }

    /// What a server of before 0.16 reads of a session.
    #[derive(serde::Deserialize)]
    struct Before {
        expires_at: u64,
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_session_that_is_nobodys_is_over_for_an_older_server() {
        let file = TempFile::new("older");
        let store = RedbStore::open(&file.0).unwrap();
        let mut signed_out = contract::session("out", 9_000);
        signed_out.locked_at = Some(500);
        let mut undone = contract::session("undone", 8_000);
        undone.undone = true;
        for (record, before) in [
            (contract::session("in", 7_000), 7_000),
            (signed_out, 0),
            (undone, 0),
        ] {
            let row = write_session(&record).unwrap();
            let old: Before = serde_json::from_slice(&row).unwrap();
            assert_eq!(old.expires_at, before, "{}", record.id);
            // Here nothing is lost, and nothing is swept before its time.
            assert!(store.save(&record, None).await.unwrap());
            assert_eq!(SessionStore::prune(&store, 1_000).await.unwrap(), 0);
            let read = store.session(&record.id).await.unwrap().unwrap();
            assert_eq!(read.expires_at, record.expires_at);
        }
        // Opened again, it is as any other.
        let mut back = store.session("out").await.unwrap().unwrap();
        let version = back.version;
        back.locked_at = None;
        assert!(store.save(&back, Some(version)).await.unwrap());
        let row = write_session(&back).unwrap();
        assert_eq!(
            serde_json::from_slice::<Before>(&row).unwrap().expires_at,
            9_000
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn keeps_state() {
        let file = TempFile::new("state");
        contract::state(&RedbStore::open(&file.0).unwrap()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn keeps_each_persons_study_decks_apart() {
        let file = TempFile::new("study");
        crate::study::contract::study(&RedbStore::open(&file.0).unwrap()).await;
        // And over a restart.
        let store = RedbStore::open(&file.0).unwrap();
        use paapeos_core::study::StudyStore;
        assert_eq!(store.decks("bo").await.unwrap().len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn keeps_installed_apps_and_their_manifests() {
        let file = TempFile::new("apps");
        crate::platform::contract::apps(&RedbStore::open(&file.0).unwrap()).await;
        // And over a restart: every key stays.
        use paapeos_core::ports::AppStore;
        let store = RedbStore::open(&file.0).unwrap();
        assert_eq!(store.person_salt([3; 32]).await.unwrap(), [1; 32]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn keeps_a_bounded_event_log() {
        let file = TempFile::new("events");
        crate::platform::contract::events(&RedbStore::open(&file.0).unwrap()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn delivers_notifications_once() {
        let file = TempFile::new("notifications");
        let store = RedbStore::open(&file.0).unwrap();
        crate::platform::contract::notifications(&store, &store).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn apps_events_and_notifications_survive_a_reopen() {
        use paapeos_core::events::{EventKind, Topic};
        let file = TempFile::new("platform-reopen");
        {
            let store = RedbStore::open(&file.0).unwrap();
            assert!(store
                .put_app(crate::platform::contract::record(1, "1.0.0"), None)
                .await
                .unwrap());
            let event = store
                .append(
                    EventKind::TaskFinished {
                        task: 1,
                        state: "succeeded".into(),
                    },
                    10,
                    100,
                )
                .await
                .unwrap();
            store
                .set_subscriptions("ana", vec![Topic::Tasks])
                .await
                .unwrap();
            store.deliver(&event, &["ana".into()], 10).await.unwrap();
            let private = store
                .notify_one(
                    "ana",
                    EventKind::DeviceAdmitted {
                        subject: "A device was let in as you".into(),
                        text: "An operator admitted a device".into(),
                        by: "operator".into(),
                        device: "phone".into(),
                        from: "browser".into(),
                        approval: None,
                        person: None,
                    },
                    11,
                    10,
                )
                .await
                .unwrap();
            assert_eq!(private, 2);
        }
        let store = RedbStore::open(&file.0).unwrap();
        assert_eq!(store.apps().await.unwrap().len(), 1);
        assert_eq!(store.last().await.unwrap(), 2);
        assert_eq!(store.delivered().await.unwrap(), 1);
        assert_eq!(store.unread("ana").await.unwrap(), 2);
        assert!(
            matches!(&store.notifications("ana", true, 10).await.unwrap()[0].event.kind, EventKind::DeviceAdmitted { by, .. } if by == "operator")
        );
        assert!(store
            .notifications("operator", false, 10)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(store.read(0, 10).await.unwrap().events.len(), 1);
        let next = store
            .append(
                EventKind::TaskFinished {
                    task: 2,
                    state: "failed".into(),
                },
                11,
                100,
            )
            .await
            .unwrap();
        assert_eq!(next.seq, 3, "sequence numbers are never reused");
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
    async fn keeps_sessions_and_refuses_stale_writes() {
        let file = TempFile::new("sessions");
        contract::sessions(&RedbStore::open(&file.0).unwrap()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn sessions_survive_a_reopen() {
        let file = TempFile::new("sessions-reopen");
        {
            let store = RedbStore::open(&file.0).unwrap();
            assert!(store
                .save(&contract::session("a", u64::MAX), None)
                .await
                .unwrap());
        }
        let store = RedbStore::open(&file.0).unwrap();
        let back = store.session("a").await.unwrap().expect("kept");
        assert_eq!(back.version, 1);
        assert_eq!(back.principal.name, "phone");
        assert!(store.save(&back, Some(1)).await.unwrap());
    }

    /// A file written by 0.9.0 has the `state`, `audit` and `health` tables
    /// and no `sessions`: it opens, keeps what it had and gains the table.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_file_from_0_9_gains_the_sessions_table() {
        let file = TempFile::new("from-0.9");
        {
            let db = Database::create(&file.0).unwrap();
            let write = db.begin_write().unwrap();
            {
                write.open_table(STATE).unwrap();
                write.open_table(HEALTH).unwrap();
                let mut audit = write.open_table(AUDIT).unwrap();
                let event =
                    serde_json::to_vec(&contract::event("old", AuditOutcome::Succeeded)).unwrap();
                audit.insert(1, event.as_slice()).unwrap();
            }
            write.commit().unwrap();
            let read = db.begin_read().unwrap();
            assert!(read.open_table(SESSIONS).is_err(), "no sessions table yet");
        }
        let store = RedbStore::open(&file.0).unwrap();
        assert_eq!(store.recent(10).await.unwrap()[0].actor, "old");
        assert!(store.sessions().await.unwrap().is_empty());
        contract::sessions(&store).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn an_unreadable_session_is_never_replaced_and_is_pruned() {
        let file = TempFile::new("sessions-garbage");
        let store = RedbStore::open(&file.0).unwrap();
        {
            let write = store.db.begin_write().unwrap();
            {
                let mut table = write.open_table(SESSIONS).unwrap();
                table.insert("bad", b"not json".as_slice()).unwrap();
            }
            write.commit().unwrap();
        }
        assert!(store.session("bad").await.is_err());
        assert!(!store
            .save(&contract::session("bad", u64::MAX), None)
            .await
            .unwrap());
        assert_eq!(SessionStore::prune(&store, 0).await.unwrap(), 1);
        assert!(store.session("bad").await.unwrap().is_none());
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

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn spends_enrolment_tokens_once() {
        let file = TempFile::new("enrol");
        pool::enrolment_tokens(&RedbStore::open(&file.0).unwrap()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn keeps_one_machine_per_physical_identity() {
        let file = TempFile::new("identity");
        pool::second_enrolment_of_the_same_identity(&RedbStore::open(&file.0).unwrap()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn compares_machine_versions() {
        let file = TempFile::new("versions");
        pool::machines_compare_versions(&RedbStore::open(&file.0).unwrap()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn replays_idempotency_keys() {
        let file = TempFile::new("idempotency");
        pool::idempotency_key_replay(&RedbStore::open(&file.0).unwrap()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn commits_all_or_nothing() {
        let file = TempFile::new("commit");
        pool::commits_are_all_or_nothing(&RedbStore::open(&file.0).unwrap()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn lists_tasks_and_attempts() {
        let file = TempFile::new("tasks");
        pool::tasks_and_attempts_are_listed(&RedbStore::open(&file.0).unwrap()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn bounds_task_logs() {
        let file = TempFile::new("logs");
        pool::logs_are_bounded(&RedbStore::open(&file.0).unwrap()).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn acceptance_a2_double_booking() {
        let file = TempFile::new("a2");
        pool::acceptance_a2_double_booking(Arc::new(RedbStore::open(&file.0).unwrap())).await;
    }

    /// The current task and attempt of `id`.
    async fn current(store: &RedbStore, id: TaskId) -> (Task, Attempt) {
        let task = store.task(id).await.unwrap().unwrap();
        let attempt = store
            .attempts(id)
            .await
            .unwrap()
            .into_iter()
            .find(|attempt| Some(attempt.generation) == task.current)
            .unwrap();
        (task, attempt)
    }

    async fn store_step(store: &RedbStore, before: (&Task, &Attempt), after: (Task, Attempt)) {
        store
            .commit(
                Changes::new()
                    .task(after.0, before.0.version)
                    .attempt(after.1),
            )
            .await
            .unwrap();
    }

    /// A3: the server stops at each crash point (after a reservation was
    /// written; after a dispatch was written; after an agent's result was
    /// received and before it was written) and starts again on the same
    /// file. No task is lost, none runs twice against its policy, and
    /// nothing stays reserved forever.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn acceptance_a3_restart_at_each_crash_point() {
        let file = TempFile::new("a3");
        let timing = Timing::default();
        let succeeded = Outcome::Succeeded { exit_code: Some(0) };
        let (reserved, dispatched, reported, machine) = {
            let store = RedbStore::open(&file.0).unwrap();
            let machine = pool::joined(&store, 1, "m", NOW).await;
            let mut ids = Vec::new();
            for name in ["reserved", "dispatched", "reported"] {
                let task = pool::submitted(&store, name, 500).await;
                store
                    .commit(pool::pass(&store, task.id, NOW).await.unwrap())
                    .await
                    .unwrap();
                ids.push(task.id);
            }
            // The second was dispatched; its answer never reached the agent.
            let (task, attempt) = current(&store, ids[1]).await;
            let next = lifecycle::dispatch(&task, &attempt, NOW, &timing).unwrap();
            store_step(&store, (&task, &attempt), next).await;
            // The third runs; its result arrives, and the server stops
            // before writing it.
            let (task, attempt) = current(&store, ids[2]).await;
            let (task2, attempt2) = lifecycle::dispatch(&task, &attempt, NOW, &timing).unwrap();
            store_step(&store, (&task, &attempt), (task2.clone(), attempt2.clone())).await;
            let lifecycle::Start::Run(task3, attempt3) = lifecycle::start(
                &task2,
                &attempt2,
                &attempt2.reference(),
                machine.incarnation,
                NOW + 1,
                &timing,
            )
            .unwrap() else {
                panic!("not started");
            };
            store_step(
                &store,
                (&task2, &attempt2),
                (task3.clone(), attempt3.clone()),
            )
            .await;
            let lost = lifecycle::finish(
                &task3,
                &attempt3,
                &attempt3.reference(),
                machine.incarnation,
                &succeeded,
                NOW + 2,
            );
            assert!(lost.is_ok(), "computed, never written");
            (ids[0], ids[1], ids[2], machine)
        };

        let back = NOW + 10_000;
        let store = RedbStore::open(&file.0).unwrap();
        // Reconcile before scheduling: nothing was lost, and the time the
        // server was down does not count against anyone.
        let active = store.active_attempts().await.unwrap();
        assert_eq!(active.len(), 3, "every attempt is still there");
        for attempt in &active {
            let moved = lifecycle::on_restart(attempt, back, &timing).unwrap();
            store.commit(Changes::new().attempt(moved)).await.unwrap();
        }
        let machine = store.machine(machine.id).await.unwrap().unwrap();
        pool::fresh(&store, &machine, back).await;

        // After the result was received: the agent sends it again, and it is
        // taken once.
        let (task, attempt) = current(&store, reported).await;
        assert_eq!(attempt.state, AttemptState::Running);
        assert!(lifecycle::expire(&task, &attempt, back + 1, &timing).is_none());
        let done = lifecycle::finish(
            &task,
            &attempt,
            &attempt.reference(),
            attempt.incarnation,
            &succeeded,
            back + 1,
        )
        .unwrap();
        store_step(&store, (&task, &attempt), done).await;
        let (task, attempt) = (
            store.task(reported).await.unwrap().unwrap(),
            store.attempts(reported).await.unwrap().remove(0),
        );
        assert!(lifecycle::finish(
            &task,
            &attempt,
            &attempt.reference(),
            attempt.incarnation,
            &succeeded,
            back + 2,
        )
        .is_err());

        // After the reservation: the agent fetches it now, and it runs once.
        let (task, attempt) = current(&store, reserved).await;
        let (task2, attempt2) = lifecycle::dispatch(&task, &attempt, back + 1, &timing).unwrap();
        store_step(&store, (&task, &attempt), (task2.clone(), attempt2.clone())).await;
        let lifecycle::Start::Run(task3, attempt3) = lifecycle::start(
            &task2,
            &attempt2,
            &attempt2.reference(),
            attempt2.incarnation,
            back + 2,
            &timing,
        )
        .unwrap() else {
            panic!("not started");
        };
        store_step(
            &store,
            (&task2, &attempt2),
            (task3.clone(), attempt3.clone()),
        )
        .await;
        let done = lifecycle::finish(
            &task3,
            &attempt3,
            &attempt3.reference(),
            attempt3.incarnation,
            &succeeded,
            back + 3,
        )
        .unwrap();
        store_step(&store, (&task3, &attempt3), done).await;

        // After the dispatch: the agent never got it, so the dispatch is
        // abandoned at its deadline, the slot is freed, and the task, which
        // never ran, waits again in its place.
        let (task, attempt) = current(&store, dispatched).await;
        assert!(lifecycle::expire(&task, &attempt, attempt.deadline_unix, &timing).is_none());
        let late = attempt.deadline_unix + 1;
        let abandoned = lifecycle::expire(&task, &attempt, late, &timing).unwrap();
        assert_eq!(abandoned.1.state, AttemptState::Abandoned);
        store_step(&store, (&task, &attempt), abandoned).await;
        assert!(
            store.active_attempts().await.unwrap().is_empty(),
            "nothing holds the machine"
        );
        let machine = store.machine(machine.id).await.unwrap().unwrap();
        pool::fresh(&store, &machine, late).await;
        store
            .commit(pool::pass(&store, dispatched, late).await.unwrap())
            .await
            .unwrap();

        drop(store);
        let store = RedbStore::open(&file.0).unwrap();
        for id in [reserved, reported] {
            let task = store.task(id).await.unwrap().unwrap();
            assert_eq!(
                (task.state, task.generation),
                (TaskState::Succeeded, 1),
                "ran once"
            );
        }
        let task = store.task(dispatched).await.unwrap().unwrap();
        assert_eq!((task.state, task.generation), (TaskState::Reserved, 2));
        let states: Vec<_> = store
            .attempts(dispatched)
            .await
            .unwrap()
            .iter()
            .map(|attempt| attempt.state)
            .collect();
        assert_eq!(
            states,
            vec![AttemptState::Abandoned, AttemptState::Reserved]
        );
        assert_eq!(store.active_attempts().await.unwrap().len(), 1);
    }

    /// A file paapeOS 0.9 wrote has no pool tables: opening it adds them,
    /// keeps what it had, and the pool works.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_file_from_before_the_pool_gains_its_tables() {
        let file = TempFile::new("v09");
        {
            let db = Database::create(&file.0).unwrap();
            let write = db.begin_write().unwrap();
            {
                write
                    .open_table(STATE)
                    .unwrap()
                    .insert("prefs/lang", b"pt".as_slice())
                    .unwrap();
                let event =
                    serde_json::to_vec(&contract::event("a", AuditOutcome::Succeeded)).unwrap();
                write
                    .open_table(AUDIT)
                    .unwrap()
                    .insert(1, event.as_slice())
                    .unwrap();
                write
                    .open_table(HEALTH)
                    .unwrap()
                    .insert(("web", 5), 2)
                    .unwrap();
            }
            write.commit().unwrap();
            let read = db.begin_read().unwrap();
            assert!(read.open_table(definition(Table::Machines)).is_err());
        }
        let store = RedbStore::open(&file.0).unwrap();
        assert_eq!(store.get("prefs/lang").await.unwrap(), Some(b"pt".to_vec()));
        assert_eq!(store.recent(10).await.unwrap().len(), 1);
        assert_eq!(
            store.history("web", 10).await.unwrap()[0].health,
            Health::Down
        );
        assert!(store.machines().await.unwrap().is_empty());
        let machine = pool::joined(&store, 1, "first", NOW).await;
        assert_eq!(machine.id, MachineId(1));
        let task = pool::submitted(&store, "t", 100).await;
        assert_eq!(task.id, TaskId(1));
        drop(store);
        // Opening it again changes nothing.
        let store = RedbStore::open(&file.0).unwrap();
        assert_eq!(store.machines().await.unwrap().len(), 1);
        assert_eq!(store.get("prefs/lang").await.unwrap(), Some(b"pt".to_vec()));
    }

    /// A file paapeOS 0.9.1 wrote has the `sessions` table and no pool
    /// tables: opening it keeps the sessions, adds the pool's tables, and
    /// both work side by side.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_file_from_0_9_1_keeps_its_sessions_and_gains_the_pool() {
        let file = TempFile::new("v091");
        {
            let db = Database::create(&file.0).unwrap();
            let write = db.begin_write().unwrap();
            {
                write.open_table(STATE).unwrap();
                write.open_table(AUDIT).unwrap();
                write.open_table(HEALTH).unwrap();
                let session = serde_json::to_vec(&contract::session("phone", u64::MAX)).unwrap();
                write
                    .open_table(SESSIONS)
                    .unwrap()
                    .insert("phone", session.as_slice())
                    .unwrap();
            }
            write.commit().unwrap();
            let read = db.begin_read().unwrap();
            assert!(read.open_table(definition(Table::Meta)).is_err());
        }
        let store = RedbStore::open(&file.0).unwrap();
        let kept = store.session("phone").await.unwrap().expect("kept");
        assert_eq!(kept.principal.name, "phone");
        assert!(store.machines().await.unwrap().is_empty());
        let machine = pool::joined(&store, 1, "first", NOW).await;
        assert_eq!(machine.id, MachineId(1));
        assert!(store.save(&kept, Some(kept.version)).await.unwrap());
        drop(store);
        let store = RedbStore::open(&file.0).unwrap();
        assert_eq!(store.sessions().await.unwrap().len(), 1);
        assert_eq!(store.machines().await.unwrap().len(), 1);
    }

    /// A file of 0.9.0 has neither: it gains both, and both work.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_file_from_0_9_0_gains_the_sessions_and_the_pool() {
        let file = TempFile::new("v090-both");
        {
            let db = Database::create(&file.0).unwrap();
            let write = db.begin_write().unwrap();
            {
                write.open_table(STATE).unwrap();
                write.open_table(AUDIT).unwrap();
                write.open_table(HEALTH).unwrap();
            }
            write.commit().unwrap();
        }
        let store = RedbStore::open(&file.0).unwrap();
        assert!(store
            .save(&contract::session("a", u64::MAX), None)
            .await
            .unwrap());
        pool::joined(&store, 1, "first", NOW).await;
        drop(store);
        let store = RedbStore::open(&file.0).unwrap();
        assert!(store.session("a").await.unwrap().is_some());
        assert_eq!(store.machines().await.unwrap().len(), 1);
    }

    #[test]
    fn a_file_from_a_newer_paapeos_is_refused() {
        let file = TempFile::new("newer");
        drop(RedbStore::open(&file.0).unwrap());
        {
            let db = Database::create(&file.0).unwrap();
            let write = db.begin_write().unwrap();
            write
                .open_table(definition(Table::Meta))
                .unwrap()
                .insert(
                    b"schema".as_slice(),
                    (records::SCHEMA + 1).to_be_bytes().as_slice(),
                )
                .unwrap();
            write.commit().unwrap();
        }
        let refused = RedbStore::open(&file.0).err().unwrap();
        assert!(refused.message().contains("newer paapeOS"), "{refused}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_failed_call_writes_nothing() {
        let file = TempFile::new("abort");
        let store = RedbStore::open(&file.0).unwrap();
        let result: Result<(), ProviderError> = store
            .pool_write(|tables| {
                tables.put(Table::Meta, b"x", b"1")?;
                assert_eq!(tables.get(Table::Meta, b"x")?, Some(b"1".to_vec()));
                Err(ProviderError::Invalid("no".into()))
            })
            .await;
        assert!(result.is_err());
        assert_eq!(
            store
                .pool(|tables| tables.get(Table::Meta, b"x"))
                .await
                .unwrap(),
            None
        );
    }
}
