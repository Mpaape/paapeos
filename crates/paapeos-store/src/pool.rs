//! The machine pool's records (ADR 9), kept the same way by every store.
//! The installed apps, the event log and the notifications (ADR 13, ADR 15)
//! use the same tables; their logic is in the `platform` module.
//!
//! Every table maps bytes to bytes, and the logic here is written once over
//! [`Tables`]: the redb store runs it inside one write transaction, the
//! memory store over a layer of pending writes it applies only when the
//! whole call succeeded. Either way a call is all or nothing: a join that
//! fails leaves its token usable, a commit whose third record conflicts
//! writes none of the three.
//!
//! | Table | Key | Value |
//! |---|---|---|
//! | `pool_meta` | a name | a number |
//! | `pool_machines` | machine id | the machine as JSON |
//! | `pool_names` | machine name | machine id |
//! | `pool_identities` | physical identity | machine id |
//! | `pool_credentials` | credential hash | machine id |
//! | `pool_machine_credentials` | machine id | credential hash |
//! | `pool_enrolments` | token hash | the enrolment as JSON |
//! | `pool_tasks` | task id | the task as JSON |
//! | `pool_active_tasks` | task id | nothing |
//! | `pool_idempotency` | actor, a zero byte, key | task id |
//! | `pool_attempts` | task id, generation | the attempt as JSON |
//! | `pool_active_attempts` | task id, generation | nothing |
//! | `pool_logs` | task id, generation, chunk number | the chunk as JSON |
//! | `pool_log_marks` | task id, generation | highest chunk number seen |
//! | `pool_log_bytes` | task id | bytes of output kept |
//!
//! Numbers are big-endian, so keys sort as the numbers do. The two
//! `active` tables index what is not final, so the scheduler and the
//! restart's reconciliation never read the whole history.

use paapeos_core::pool::{
    Attempt, AttemptKey, Changes, Enrolment, EnrolmentError, Join, Joined, LogChunk, LogCursor,
    Machine, MachineId, Origin, SecretHash, StoreError, StoreResult, Submission, Submitted, Task,
    TaskId, TaskQuery, TaskRequest, Write,
};
use paapeos_core::ports::{ProviderError, ProviderResult};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::ops::Bound;

/// The version of the pool's records this build writes. A file with a
/// higher one comes from a newer paapeOS and is refused.
pub(crate) const SCHEMA: u64 = 1;

const SCHEMA_KEY: &[u8] = b"schema";
const NEXT_MACHINE: &[u8] = b"next_machine";
const NEXT_TASK: &[u8] = b"next_task";

/// One of the pool's tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Table {
    Meta,
    Machines,
    Names,
    Identities,
    Credentials,
    MachineCredentials,
    Enrolments,
    Tasks,
    ActiveTasks,
    Idempotency,
    Attempts,
    ActiveAttempts,
    Logs,
    LogMarks,
    LogBytes,
    Apps,
    AppManifests,
    Events,
    EventMeta,
    Subscriptions,
    Notifications,
    NotifyMeta,
    CommsMeta,
    CommsMessages,
    CommsDedup,
    CommsDeliveries,
    CommsDue,
    CommsInFlight,
    CommsSent,
    CommsStats,
    StudyDecks,
    StudyCards,
    StudyCardIndex,
}

impl Table {
    /// Every table, to create them when a file is opened.
    pub(crate) const ALL: [Table; 33] = [
        Table::Meta,
        Table::Machines,
        Table::Names,
        Table::Identities,
        Table::Credentials,
        Table::MachineCredentials,
        Table::Enrolments,
        Table::Tasks,
        Table::ActiveTasks,
        Table::Idempotency,
        Table::Attempts,
        Table::ActiveAttempts,
        Table::Logs,
        Table::LogMarks,
        Table::LogBytes,
        Table::Apps,
        Table::AppManifests,
        Table::Events,
        Table::EventMeta,
        Table::Subscriptions,
        Table::Notifications,
        Table::NotifyMeta,
        Table::CommsMeta,
        Table::CommsMessages,
        Table::CommsDedup,
        Table::CommsDeliveries,
        Table::CommsDue,
        Table::CommsInFlight,
        Table::CommsSent,
        Table::CommsStats,
        Table::StudyDecks,
        Table::StudyCards,
        Table::StudyCardIndex,
    ];

    /// Its name in the file.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Table::Meta => "pool_meta",
            Table::Machines => "pool_machines",
            Table::Names => "pool_names",
            Table::Identities => "pool_identities",
            Table::Credentials => "pool_credentials",
            Table::MachineCredentials => "pool_machine_credentials",
            Table::Enrolments => "pool_enrolments",
            Table::Tasks => "pool_tasks",
            Table::ActiveTasks => "pool_active_tasks",
            Table::Idempotency => "pool_idempotency",
            Table::Attempts => "pool_attempts",
            Table::ActiveAttempts => "pool_active_attempts",
            Table::Logs => "pool_logs",
            Table::LogMarks => "pool_log_marks",
            Table::LogBytes => "pool_log_bytes",
            Table::Apps => "apps",
            Table::AppManifests => "app_manifests",
            Table::Events => "events",
            Table::EventMeta => "event_meta",
            Table::Subscriptions => "notify_subscriptions",
            Table::Notifications => "notifications",
            Table::NotifyMeta => "notify_meta",
            Table::CommsMeta => "comms_meta",
            Table::CommsMessages => "comms_messages",
            Table::CommsDedup => "comms_dedup",
            Table::CommsDeliveries => "comms_deliveries",
            Table::CommsDue => "comms_due",
            Table::CommsInFlight => "comms_in_flight",
            Table::CommsSent => "comms_sent",
            Table::CommsStats => "comms_stats",
            Table::StudyDecks => "study_decks",
            Table::StudyCards => "study_cards",
            Table::StudyCardIndex => "study_card_index",
        }
    }
}

/// A key and its value.
pub(crate) type Entry = (Vec<u8>, Vec<u8>);

/// Reading the pool's tables.
pub(crate) trait Tables {
    /// The value under `key`.
    fn get(&self, table: Table, key: &[u8]) -> ProviderResult<Option<Vec<u8>>>;

    /// The entries between `from` and `to`, in key order or reversed, at
    /// most `limit`.
    fn scan(
        &self,
        table: Table,
        from: Bound<&[u8]>,
        to: Bound<&[u8]>,
        reverse: bool,
        limit: usize,
    ) -> ProviderResult<Vec<Entry>>;
}

/// Writing them, inside a transaction the caller commits only when the
/// whole call succeeded.
pub(crate) trait TablesMut: Tables {
    /// Sets `key` to `value`.
    fn put(&mut self, table: Table, key: &[u8], value: &[u8]) -> ProviderResult<()>;

    /// Removes `key`; removing a key that is not there is not an error.
    fn remove(&mut self, table: Table, key: &[u8]) -> ProviderResult<()>;
}

/// Whether the bounds hold nothing, in a way a range would panic on.
pub(crate) fn inverted(from: Bound<&[u8]>, to: Bound<&[u8]>) -> bool {
    match (from, to) {
        (Bound::Excluded(start), Bound::Excluded(end)) => start >= end,
        (Bound::Included(start) | Bound::Excluded(start), Bound::Included(end))
        | (Bound::Included(start), Bound::Excluded(end)) => start > end,
        _ => false,
    }
}

/// Whether `key` is between the bounds.
pub(crate) fn within(key: &[u8], from: Bound<&[u8]>, to: Bound<&[u8]>) -> bool {
    let above = match from {
        Bound::Included(start) => key >= start,
        Bound::Excluded(start) => key > start,
        Bound::Unbounded => true,
    };
    let below = match to {
        Bound::Included(end) => key <= end,
        Bound::Excluded(end) => key < end,
        Bound::Unbounded => true,
    };
    above && below
}

// ---------------------------------------------------------------- encoding

pub(crate) fn number_key(number: u64) -> [u8; 8] {
    number.to_be_bytes()
}

fn attempt_key(task: TaskId, generation: u32) -> [u8; 12] {
    let mut key = [0u8; 12];
    key[..8].copy_from_slice(&task.0.to_be_bytes());
    key[8..].copy_from_slice(&generation.to_be_bytes());
    key
}

fn log_key(task: TaskId, generation: u32, seq: u64) -> [u8; 20] {
    let mut key = [0u8; 20];
    key[..12].copy_from_slice(&attempt_key(task, generation));
    key[12..].copy_from_slice(&seq.to_be_bytes());
    key
}

fn idempotency_key(actor: &str, key: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(actor.len() + 1 + key.len());
    bytes.extend_from_slice(actor.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(key.as_bytes());
    bytes
}

fn damaged(what: &str) -> ProviderError {
    ProviderError::Invalid(format!("state store: pool: {what} is damaged"))
}

pub(crate) fn number(bytes: &[u8], what: &str) -> ProviderResult<u64> {
    <[u8; 8]>::try_from(bytes)
        .map(u64::from_be_bytes)
        .map_err(|_| damaged(what))
}

pub(crate) fn encode<T: Serialize>(value: &T) -> ProviderResult<Vec<u8>> {
    serde_json::to_vec(value)
        .map_err(|error| ProviderError::Invalid(format!("state store: pool: {error}")))
}

pub(crate) fn decode<T: DeserializeOwned>(bytes: &[u8], what: &str) -> ProviderResult<T> {
    serde_json::from_slice(bytes)
        .map_err(|error| ProviderError::Invalid(format!("state store: pool: {what}: {error}")))
}

pub(crate) fn read<T: DeserializeOwned>(
    tables: &impl Tables,
    table: Table,
    key: &[u8],
    what: &str,
) -> ProviderResult<Option<T>> {
    tables
        .get(table, key)?
        .map(|bytes| decode(&bytes, what))
        .transpose()
}

pub(crate) fn everything(tables: &impl Tables, table: Table) -> ProviderResult<Vec<Entry>> {
    tables.scan(table, Bound::Unbounded, Bound::Unbounded, false, usize::MAX)
}

/// The record at `key`, checked against the version a write expects:
/// `None` when it must not exist yet.
fn expect<T: DeserializeOwned>(
    tables: &impl Tables,
    table: Table,
    key: &[u8],
    expected: Option<u64>,
    version: fn(&T) -> u64,
    what: &str,
) -> StoreResult<Option<T>> {
    let found: Option<T> = read(tables, table, key, what)?;
    match (expected, &found) {
        (None, None) => Ok(None),
        (None, Some(_)) => Err(StoreError::Conflict(format!("{what} exists already"))),
        (Some(_), None) => Err(StoreError::NotFound(what.to_string())),
        (Some(expected), Some(record)) if version(record) != expected => Err(StoreError::Conflict(
            format!("{what} is at version {}, not {expected}", version(record)),
        )),
        (Some(_), Some(_)) => Ok(found),
    }
}

/// Takes the next number of a counter, from 1.
fn next_number(tables: &mut impl TablesMut, counter: &[u8]) -> ProviderResult<u64> {
    let next = match tables.get(Table::Meta, counter)? {
        Some(bytes) => number(&bytes, "a counter")?,
        None => 1,
    };
    let after = next.checked_add(1).ok_or_else(|| damaged("a counter"))?;
    tables.put(Table::Meta, counter, &number_key(after))?;
    Ok(next)
}

/// Marks the records with this build's schema, or refuses records written
/// by a newer one.
pub(crate) fn prepare(tables: &mut impl TablesMut) -> ProviderResult<()> {
    match tables.get(Table::Meta, SCHEMA_KEY)? {
        None => tables.put(Table::Meta, SCHEMA_KEY, &number_key(SCHEMA)),
        Some(bytes) => {
            let found = number(&bytes, "the schema")?;
            if found > SCHEMA {
                Err(ProviderError::Invalid(format!(
                    "state store: the pool's records are from a newer paapeOS \
                     (schema {found}; this one reads up to {SCHEMA})"
                )))
            } else {
                Ok(())
            }
        }
    }
}

// ---------------------------------------------------------------- machines

pub(crate) fn machines(tables: &impl Tables) -> ProviderResult<Vec<Machine>> {
    everything(tables, Table::Machines)?
        .iter()
        .map(|(_, value)| decode(value, "a machine"))
        .collect()
}

pub(crate) fn machine(tables: &impl Tables, id: MachineId) -> ProviderResult<Option<Machine>> {
    read(tables, Table::Machines, &number_key(id.0), "a machine")
}

pub(crate) fn authenticate(
    tables: &impl Tables,
    credential: &SecretHash,
) -> ProviderResult<Option<MachineId>> {
    tables
        .get(Table::Credentials, &credential.0)?
        .map(|bytes| number(&bytes, "a credential").map(MachineId))
        .transpose()
}

pub(crate) fn create_enrolment(
    tables: &mut impl TablesMut,
    enrolment: &Enrolment,
) -> StoreResult<()> {
    if tables.get(Table::Enrolments, &enrolment.hash.0)?.is_some() {
        return Err(StoreError::Conflict(
            "an enrolment token with this hash exists".to_string(),
        ));
    }
    tables.put(Table::Enrolments, &enrolment.hash.0, &encode(enrolment)?)?;
    Ok(())
}

/// Points `key` of an index at `owner`, unless another machine has it.
fn claim(
    tables: &mut impl TablesMut,
    table: Table,
    key: &[u8],
    owner: MachineId,
    taken: impl FnOnce() -> StoreError,
) -> StoreResult<()> {
    match tables.get(table, key)? {
        Some(bytes) if number(&bytes, "an index")? != owner.0 => Err(taken()),
        Some(_) => Ok(()),
        None => Ok(tables.put(table, key, &number_key(owner.0))?),
    }
}

/// Removes `key` of an index if it points at `owner`.
fn release(
    tables: &mut impl TablesMut,
    table: Table,
    key: &[u8],
    owner: MachineId,
) -> ProviderResult<()> {
    match tables.get(table, key)? {
        Some(bytes) if number(&bytes, "an index")? == owner.0 => tables.remove(table, key),
        _ => Ok(()),
    }
}

/// Writes `machine` over `old`, the record it replaces, keeping the name
/// and identity indexes: a name or a physical identity belongs to one
/// machine.
fn put_machine(
    tables: &mut impl TablesMut,
    machine: &Machine,
    old: Option<&Machine>,
) -> StoreResult<()> {
    claim(
        tables,
        Table::Names,
        machine.name.as_bytes(),
        machine.id,
        || StoreError::NameTaken(machine.name.clone()),
    )?;
    claim(
        tables,
        Table::Identities,
        machine.identity.as_bytes(),
        machine.id,
        || {
            StoreError::Conflict(format!(
                "another machine has the physical identity of machine {}",
                machine.id
            ))
        },
    )?;
    if let Some(old) = old {
        if old.name != machine.name {
            release(tables, Table::Names, old.name.as_bytes(), old.id)?;
        }
        if old.identity != machine.identity {
            release(tables, Table::Identities, old.identity.as_bytes(), old.id)?;
        }
    }
    tables.put(
        Table::Machines,
        &number_key(machine.id.0),
        &encode(machine)?,
    )?;
    Ok(())
}

/// Forgets the credential of machine `id`, if it has one.
fn drop_credential(tables: &mut impl TablesMut, id: MachineId) -> ProviderResult<()> {
    let key = number_key(id.0);
    if let Some(hash) = tables.get(Table::MachineCredentials, &key)? {
        tables.remove(Table::Credentials, &hash)?;
        tables.remove(Table::MachineCredentials, &key)?;
    }
    Ok(())
}

pub(crate) fn join(tables: &mut impl TablesMut, join: Join) -> StoreResult<Joined> {
    let Some(mut enrolment) =
        read::<Enrolment>(tables, Table::Enrolments, &join.token.0, "an enrolment")?
    else {
        return Err(EnrolmentError::Unknown.into());
    };
    enrolment.usable(join.now)?;
    let identity = join.registration.identity.clone();
    let existing = match tables.get(Table::Identities, identity.as_bytes())? {
        Some(bytes) => {
            let id = MachineId(number(&bytes, "an index")?);
            let found = machine(tables, id)?;
            if found.is_none() {
                tables.remove(Table::Identities, identity.as_bytes())?;
            }
            found
        }
        None => None,
    };
    // A token made for a machine enrols that machine again, and nothing
    // else; any other token enrols one already in the pool only with the
    // credential it holds.
    match (&existing, enrolment.machine) {
        (Some(old), Some(made_for)) if old.id != made_for => {
            return Err(EnrolmentError::ForAnotherMachine.into())
        }
        (None, Some(_)) => return Err(EnrolmentError::ForAnotherMachine.into()),
        (Some(old), None) if !holds_credential(tables, old.id, join.previous.as_ref())? => {
            return Err(StoreError::IdentityTaken(old.id))
        }
        _ => {}
    }
    let (machine, replaced) = match existing {
        Some(old) => {
            let next = old.reenrolled(join.registration, join.now);
            put_machine(tables, &next, Some(&old))?;
            drop_credential(tables, old.id)?;
            (next, Some(old))
        }
        None => {
            let id = MachineId(next_number(tables, NEXT_MACHINE)?);
            let machine = Machine::new(id, join.registration, Origin::Agent, join.now);
            put_machine(tables, &machine, None)?;
            (machine, None)
        }
    };
    if tables
        .get(Table::Credentials, &join.credential.0)?
        .is_some()
    {
        return Err(StoreError::Conflict(
            "a machine credential with this hash exists".to_string(),
        ));
    }
    let key = number_key(machine.id.0);
    tables.put(Table::Credentials, &join.credential.0, &key)?;
    tables.put(Table::MachineCredentials, &key, &join.credential.0)?;
    enrolment.used = Some((machine.id, join.now));
    tables.put(Table::Enrolments, &join.token.0, &encode(&enrolment)?)?;
    Ok(Joined { machine, replaced })
}

pub(crate) fn update_machine(
    tables: &mut impl TablesMut,
    machine: &Machine,
    expected: u64,
) -> StoreResult<()> {
    let old = expect::<Machine>(
        tables,
        Table::Machines,
        &number_key(machine.id.0),
        Some(expected),
        |machine| machine.version,
        &format!("machine {}", machine.id),
    )?;
    put_machine(tables, machine, old.as_ref())
}

/// Whether `credential` (a hash) is the current credential of machine `id`.
fn holds_credential(
    tables: &mut impl TablesMut,
    id: MachineId,
    credential: Option<&SecretHash>,
) -> StoreResult<bool> {
    let Some(credential) = credential else {
        return Ok(false);
    };
    Ok(match tables.get(Table::Credentials, &credential.0)? {
        Some(bytes) => MachineId(number(&bytes, "an index")?) == id,
        None => false,
    })
}

pub(crate) fn remove_machine(
    tables: &mut impl TablesMut,
    id: MachineId,
) -> StoreResult<Option<Machine>> {
    let Some(old) = machine(tables, id)? else {
        return Ok(None);
    };
    tables.remove(Table::Machines, &number_key(id.0))?;
    release(tables, Table::Names, old.name.as_bytes(), id)?;
    release(tables, Table::Identities, old.identity.as_bytes(), id)?;
    drop_credential(tables, id)?;
    Ok(Some(old))
}

pub(crate) fn prune_enrolments(tables: &mut impl TablesMut, before: u64) -> ProviderResult<usize> {
    let mut removed = 0;
    for (key, value) in everything(tables, Table::Enrolments)? {
        let enrolment: Enrolment = decode(&value, "an enrolment")?;
        let spent = enrolment.used.is_some_and(|(_, at)| at < before);
        if enrolment.expires_unix < before || spent {
            tables.remove(Table::Enrolments, &key)?;
            removed += 1;
        }
    }
    Ok(removed)
}

// ---------------------------------------------------------------- tasks

/// Writes `task` and keeps the index of tasks that are not final.
fn put_task(tables: &mut impl TablesMut, task: &Task) -> ProviderResult<()> {
    let key = number_key(task.id.0);
    tables.put(Table::Tasks, &key, &encode(task)?)?;
    if task.state.is_final() {
        tables.remove(Table::ActiveTasks, &key)
    } else {
        tables.put(Table::ActiveTasks, &key, &[])
    }
}

/// Writes `attempt` and keeps the index of attempts that are not final.
fn put_attempt(tables: &mut impl TablesMut, attempt: &Attempt) -> ProviderResult<()> {
    let key = attempt_key(attempt.task, attempt.generation);
    tables.put(Table::Attempts, &key, &encode(attempt)?)?;
    if attempt.state.is_final() {
        tables.remove(Table::ActiveAttempts, &key)
    } else {
        tables.put(Table::ActiveAttempts, &key, &[])
    }
}

/// Whether a task was created from this request: a replay must ask for the
/// same thing.
fn same_request(task: &Task, request: &TaskRequest) -> bool {
    task.name == request.name
        && task.kind == request.kind
        && task.profile == request.profile
        && task.spec == request.spec
        && task.inputs == request.inputs
        && task.retry == request.retry
        && task.max_attempts == request.max_attempts
        && task.priority == request.priority
}

pub(crate) fn submit(
    tables: &mut impl TablesMut,
    submission: Submission,
) -> StoreResult<Submitted> {
    let replay_key = submission
        .request
        .idempotency_key
        .as_deref()
        .map(|key| idempotency_key(&submission.actor, key));
    if let Some(replay_key) = &replay_key {
        if let Some(bytes) = tables.get(Table::Idempotency, replay_key)? {
            let id = TaskId(number(&bytes, "an idempotency key")?);
            let task = task(tables, id)?.ok_or_else(|| damaged("an idempotency key"))?;
            if !same_request(&task, &submission.request) {
                return Err(StoreError::Conflict(format!(
                    "the idempotency key was used for task {id}, which asked for something else"
                )));
            }
            return Ok(Submitted {
                task,
                replayed: true,
            });
        }
    }
    let id = TaskId(next_number(tables, NEXT_TASK)?);
    let task = Task::new(
        id,
        submission.request,
        submission.requirements,
        &submission.actor,
        submission.now,
    );
    put_task(tables, &task)?;
    if let Some(replay_key) = replay_key {
        tables.put(Table::Idempotency, &replay_key, &number_key(id.0))?;
    }
    Ok(Submitted {
        task,
        replayed: false,
    })
}

pub(crate) fn task(tables: &impl Tables, id: TaskId) -> ProviderResult<Option<Task>> {
    read(tables, Table::Tasks, &number_key(id.0), "a task")
}

pub(crate) fn tasks(tables: &impl Tables, query: TaskQuery) -> ProviderResult<Vec<Task>> {
    let before = query.before.map(|before| number_key(before.0));
    let to = before
        .as_ref()
        .map_or(Bound::Unbounded, |key| Bound::Excluded(&key[..]));
    let index = if query.active_only {
        Table::ActiveTasks
    } else {
        Table::Tasks
    };
    let mut found = Vec::new();
    for (key, value) in tables.scan(index, Bound::Unbounded, to, true, query.limit)? {
        let task = if query.active_only {
            match read(tables, Table::Tasks, &key, "a task")? {
                Some(task) => task,
                None => continue,
            }
        } else {
            decode(&value, "a task")?
        };
        if query.matches(&task) {
            found.push(task);
        }
    }
    Ok(found)
}

pub(crate) fn attempts(tables: &impl Tables, task: TaskId) -> ProviderResult<Vec<Attempt>> {
    let from = attempt_key(task, 0);
    let to = attempt_key(task, u32::MAX);
    tables
        .scan(
            Table::Attempts,
            Bound::Included(&from),
            Bound::Included(&to),
            false,
            usize::MAX,
        )?
        .iter()
        .map(|(_, value)| decode(value, "an attempt"))
        .collect()
}

pub(crate) fn active_attempts(tables: &impl Tables) -> ProviderResult<Vec<Attempt>> {
    let mut found = Vec::new();
    for (key, _) in everything(tables, Table::ActiveAttempts)? {
        if let Some(attempt) = read(tables, Table::Attempts, &key, "an attempt")? {
            found.push(attempt);
        }
    }
    Ok(found)
}

pub(crate) fn commit(tables: &mut impl TablesMut, changes: Changes) -> StoreResult<()> {
    for Write { record, expected } in changes.tasks {
        expect::<Task>(
            tables,
            Table::Tasks,
            &number_key(record.id.0),
            expected,
            |task| task.version,
            &format!("task {}", record.id),
        )?;
        put_task(tables, &record)?;
    }
    for Write { record, expected } in changes.attempts {
        expect::<Attempt>(
            tables,
            Table::Attempts,
            &attempt_key(record.task, record.generation),
            expected,
            |attempt| attempt.version,
            &format!("attempt {}", record.key()),
        )?;
        put_attempt(tables, &record)?;
    }
    for Write { record, expected } in changes.machines {
        let old = expect::<Machine>(
            tables,
            Table::Machines,
            &number_key(record.id.0),
            expected,
            |machine| machine.version,
            &format!("machine {}", record.id),
        )?;
        put_machine(tables, &record, old.as_ref())?;
    }
    Ok(())
}

// ---------------------------------------------------------------- logs

pub(crate) fn append_log(
    tables: &mut impl TablesMut,
    attempt: AttemptKey,
    chunk: &LogChunk,
    limit_bytes: u64,
) -> StoreResult<bool> {
    let mark_key = attempt_key(attempt.task, attempt.generation);
    if tables.get(Table::Attempts, &mark_key)?.is_none() {
        return Err(StoreError::NotFound(format!("attempt {attempt}")));
    }
    if let Some(bytes) = tables.get(Table::LogMarks, &mark_key)? {
        if chunk.seq <= number(&bytes, "a log mark")? {
            return Ok(false);
        }
    }
    tables.put(Table::LogMarks, &mark_key, &number_key(chunk.seq))?;
    let new_key = log_key(attempt.task, attempt.generation, chunk.seq);
    tables.put(Table::Logs, &new_key, &encode(chunk)?)?;
    let size_key = number_key(attempt.task.0);
    let mut size = match tables.get(Table::LogBytes, &size_key)? {
        Some(bytes) => number(&bytes, "a log size")?,
        None => 0,
    } + chunk.text.len() as u64;
    // Beyond the limit, the oldest output goes first; the newest chunk
    // always stays.
    let first = log_key(attempt.task, 0, 0);
    while size > limit_bytes {
        let oldest = tables.scan(
            Table::Logs,
            Bound::Included(&first),
            Bound::Excluded(&new_key),
            false,
            64,
        )?;
        if oldest.is_empty() {
            break;
        }
        for (key, value) in oldest {
            if size <= limit_bytes {
                break;
            }
            let dropped: LogChunk = decode(&value, "a log chunk")?;
            tables.remove(Table::Logs, &key)?;
            size = size.saturating_sub(dropped.text.len() as u64);
        }
    }
    tables.put(Table::LogBytes, &size_key, &number_key(size))?;
    Ok(true)
}

pub(crate) fn logs(
    tables: &impl Tables,
    task: TaskId,
    after: Option<LogCursor>,
    limit: usize,
) -> ProviderResult<Vec<(AttemptKey, LogChunk)>> {
    let first = log_key(task, 0, 0);
    let last = log_key(task, u32::MAX, u64::MAX);
    let start = after.map(|cursor| log_key(task, cursor.generation, cursor.seq));
    let from = start
        .as_ref()
        .map_or(Bound::Included(&first[..]), |key| Bound::Excluded(&key[..]));
    tables
        .scan(Table::Logs, from, Bound::Included(&last), false, limit)?
        .iter()
        .map(|(key, value)| {
            let generation = key
                .get(8..12)
                .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
                .map(u32::from_be_bytes)
                .ok_or_else(|| damaged("a log key"))?;
            Ok((
                AttemptKey { task, generation },
                decode(value, "a log chunk")?,
            ))
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod contract {
    //! What every store must do with the pool, run against each of them.

    use paapeos_core::pool::{
        lifecycle, schedule, Arch, AttemptKey, AttemptState, Changes, Decision, Enrolment,
        EnrolmentError, Holding, Join, LogChunk, LogCursor, LogStream, Machine, MachineId, Os,
        Outcome, PoolView, ProcessSpec, Registration, RunnerKind, Sample, SecretHash, StoreError,
        Submission, Task, TaskId, TaskQuery, TaskRequest, TaskSpec, TaskState, Timing,
    };
    use paapeos_core::ports::PoolStore;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    pub(crate) const NOW: u64 = 1_000_000;

    pub(crate) fn hash(byte: u8) -> SecretHash {
        SecretHash([byte; 32])
    }

    pub(crate) fn registration(name: &str, identity: &str) -> Registration {
        Registration::new(
            name,
            identity,
            Arch::Amd64,
            Os::Linux,
            4,
            8 << 30,
            vec![RunnerKind::Process],
        )
    }

    pub(crate) fn enrolment(byte: u8, expires: u64) -> Enrolment {
        Enrolment {
            hash: hash(byte),
            created_by: "operator".into(),
            created_unix: NOW,
            expires_unix: expires,
            note: None,
            used: None,
            machine: None,
        }
    }

    pub(crate) fn request(name: &str) -> TaskRequest {
        TaskRequest::new(
            name,
            "build",
            "builds",
            TaskSpec::Process(ProcessSpec::new("true")),
        )
    }

    pub(crate) fn submission(request: TaskRequest, actor: &str) -> Submission {
        let requirements = request.requirements.clone();
        Submission {
            request,
            requirements,
            actor: actor.into(),
            now: NOW,
        }
    }

    /// A machine that joined with token `byte` and sent a sample at `now`.
    pub(crate) async fn joined(store: &dyn PoolStore, byte: u8, name: &str, now: u64) -> Machine {
        store
            .create_enrolment(enrolment(byte, now + 3600))
            .await
            .unwrap();
        let joined = store
            .join(Join {
                token: hash(byte),
                registration: registration(name, &format!("identity-of-{name}-000000")),
                credential: hash(byte.wrapping_add(100)),
                now,
                previous: None,
            })
            .await
            .unwrap();
        fresh(store, &joined.machine, now).await
    }

    /// `machine` with a new sample at `now`, written.
    pub(crate) async fn fresh(store: &dyn PoolStore, machine: &Machine, now: u64) -> Machine {
        let seq = machine.sample.as_ref().map_or(1, |sample| sample.seq + 1);
        let sample = Sample {
            seq,
            received_unix: now,
            cpu_free_millis: u64::from(machine.cpu_cores) * 1000,
            memory_free_bytes: machine.memory_bytes,
            disk_free_bytes: 0,
            usage: Vec::new(),
            interfaces: Vec::new(),
            power: None,
        };
        let next = machine.with_sample(sample, now).unwrap().seen(now);
        store
            .update_machine(next.clone(), machine.version)
            .await
            .unwrap();
        next
    }

    pub(crate) async fn submitted(store: &dyn PoolStore, name: &str, cpu: u64) -> Task {
        let mut request = request(name);
        request.requirements.cpu_millis = cpu;
        store
            .submit(submission(request, "operator"))
            .await
            .unwrap()
            .task
    }

    /// One scheduling pass over what the store holds now, for `task`: the
    /// changes of its reservation, or `None` when it waits.
    pub(crate) async fn pass(store: &dyn PoolStore, task: TaskId, now: u64) -> Option<Changes> {
        let timing = Timing::default();
        let machines = store.machines().await.unwrap();
        let holdings = Holding::all(&store.active_attempts().await.unwrap());
        let task = store.task(task).await.unwrap().unwrap();
        let view = PoolView {
            machines: &machines,
            holdings: &holdings,
            now,
            timing: &timing,
            power: &paapeos_core::pool::PowerSettings::default(),
            reconciled_since: 0,
        };
        let Decision::Place(placement) = schedule(&task, &view) else {
            return None;
        };
        let machine = machines
            .iter()
            .find(|machine| machine.id == placement.machine)
            .unwrap();
        let (next, attempt, touched) =
            lifecycle::reserve(&task, machine, &placement, now, &timing).unwrap();
        Some(
            Changes::new()
                .task(next, task.version)
                .attempt(attempt)
                .machine(touched, machine.version),
        )
    }

    pub(crate) async fn enrolment_tokens(store: &dyn PoolStore) {
        store
            .create_enrolment(enrolment(1, NOW + 60))
            .await
            .unwrap();
        assert!(matches!(
            store.create_enrolment(enrolment(1, NOW + 60)).await,
            Err(StoreError::Conflict(_))
        ));
        let join = |token: u8, name: &str, credential: u8, now: u64| Join {
            token: hash(token),
            registration: registration(name, &format!("identity-of-{name}-000000")),
            credential: hash(credential),
            now,
            previous: None,
        };
        assert_eq!(
            store.join(join(9, "a", 50, NOW)).await,
            Err(StoreError::Enrolment(EnrolmentError::Unknown))
        );
        assert_eq!(
            store.join(join(1, "a", 50, NOW + 61)).await,
            Err(StoreError::Enrolment(EnrolmentError::Expired))
        );
        let first = store.join(join(1, "a", 50, NOW)).await.unwrap();
        assert_eq!(first.machine.id, MachineId(1));
        assert!(first.replaced.is_none());
        assert_eq!(
            store.join(join(1, "b", 51, NOW)).await,
            Err(StoreError::Enrolment(EnrolmentError::Used)),
            "a token is used once"
        );
        assert_eq!(
            store.authenticate(&hash(50)).await.unwrap(),
            Some(MachineId(1))
        );
        assert_eq!(store.authenticate(&hash(51)).await.unwrap(), None);

        // A failed join writes nothing: the token stays usable.
        store
            .create_enrolment(enrolment(2, NOW + 60))
            .await
            .unwrap();
        let mut twin = join(2, "a", 52, NOW);
        twin.registration.identity = "identity-of-another-one".into();
        assert_eq!(
            store.join(twin).await,
            Err(StoreError::NameTaken("a".into()))
        );
        assert_eq!(store.authenticate(&hash(52)).await.unwrap(), None);
        let second = store.join(join(2, "b", 52, NOW)).await.unwrap();
        assert_eq!(second.machine.id, MachineId(2));
        assert_eq!(store.machines().await.unwrap().len(), 2);

        // Pruning removes what expired or was used before the cut.
        store
            .create_enrolment(enrolment(3, NOW + 600))
            .await
            .unwrap();
        assert_eq!(store.prune_enrolments(NOW + 100).await.unwrap(), 2);
        assert_eq!(store.prune_enrolments(NOW + 100).await.unwrap(), 0);
        assert_eq!(store.prune_enrolments(NOW + 601).await.unwrap(), 1);
    }

    /// Edge case: a second enrolment of the same physical identity.
    pub(crate) async fn second_enrolment_of_the_same_identity(store: &dyn PoolStore) {
        let first = joined(store, 1, "lab-1", NOW).await;
        let labelled = first
            .with_operator_labels(BTreeMap::from([("zone".to_string(), "a".to_string())]))
            .unwrap()
            .drained(true);
        store
            .update_machine(labelled.clone(), first.version)
            .await
            .unwrap();
        store
            .create_enrolment(enrolment(2, NOW + 60))
            .await
            .unwrap();
        let rejoin = |previous: Option<SecretHash>| Join {
            token: hash(2),
            registration: registration("lab-1-new", "identity-of-lab-1-000000"),
            credential: hash(77),
            now: NOW + 10,
            previous,
        };
        // A token made for no machine, and no proof: the identity alone
        // takes nothing over, and nothing is written.
        for previous in [None, Some(hash(99))] {
            assert_eq!(
                store.join(rejoin(previous)).await,
                Err(StoreError::IdentityTaken(first.id))
            );
        }
        assert_eq!(
            store.authenticate(&hash(101)).await.unwrap(),
            Some(first.id),
            "the machine's credential was revoked by a join that proved nothing"
        );
        let again = store.join(rejoin(Some(hash(101)))).await.unwrap();
        assert_eq!(again.machine.id, first.id, "the same machine, never a twin");
        assert_eq!(again.machine.incarnation, first.incarnation + 1);
        assert_eq!(again.machine.name, "lab-1-new");
        assert!(again.machine.drain, "the drain stays");
        assert!(
            again.machine.operator_labels().is_empty(),
            "trust is not inherited"
        );
        assert_eq!(again.replaced.unwrap().id, first.id);
        assert_eq!(store.machines().await.unwrap().len(), 1);
        assert_eq!(
            store.authenticate(&hash(101)).await.unwrap(),
            None,
            "the old credential no longer works"
        );
        assert_eq!(store.authenticate(&hash(77)).await.unwrap(), Some(first.id));
        // The old name is free again, for another machine.
        store
            .create_enrolment(enrolment(3, NOW + 600))
            .await
            .unwrap();
        let mut other = rejoin(None);
        other.token = hash(3);
        other.credential = hash(79);
        other.registration = registration("lab-1", "identity-of-another-lab-1");
        assert_ne!(store.join(other).await.unwrap().machine.id, first.id);

        // A token an operator made for the machine enrols it again without
        // its credential (it was lost), and serves no other machine.
        let mut made_for = enrolment(4, NOW + 600);
        made_for.machine = Some(first.id);
        store.create_enrolment(made_for).await.unwrap();
        let mut elsewhere = rejoin(None);
        elsewhere.token = hash(4);
        elsewhere.registration = registration("stranger", "identity-of-stranger-0000");
        assert_eq!(
            store.join(elsewhere).await,
            Err(StoreError::Enrolment(EnrolmentError::ForAnotherMachine))
        );
        let mut lost = rejoin(None);
        lost.token = hash(4);
        lost.credential = hash(78);
        lost.registration.name = "lab-1-again".into();
        let third = store.join(lost).await.unwrap();
        assert_eq!(third.machine.id, first.id);
        assert_eq!(store.authenticate(&hash(78)).await.unwrap(), Some(first.id));
    }

    pub(crate) async fn machines_compare_versions(store: &dyn PoolStore) {
        let a = joined(store, 1, "a", NOW).await;
        let b = joined(store, 2, "b", NOW).await;
        let stale = a.drained(true);
        assert!(matches!(
            store.update_machine(stale, a.version - 1).await,
            Err(StoreError::Conflict(_))
        ));
        let mut renamed = b.touched();
        renamed.name = "a".into();
        assert_eq!(
            store.update_machine(renamed, b.version).await,
            Err(StoreError::NameTaken("a".into()))
        );
        let removed = store.remove_machine(a.id).await.unwrap().unwrap();
        assert_eq!(removed.name, "a");
        assert_eq!(store.remove_machine(a.id).await.unwrap(), None);
        assert_eq!(store.authenticate(&hash(101)).await.unwrap(), None);
        assert!(matches!(
            store.update_machine(a.drained(true), a.version).await,
            Err(StoreError::NotFound(_))
        ));
        let mut renamed = b.touched();
        renamed.name = "a".into();
        store.update_machine(renamed, b.version).await.unwrap();
        assert_eq!(store.machine(b.id).await.unwrap().unwrap().name, "a");
        // A removed machine's number is never given again.
        let c = joined(store, 3, "c", NOW).await;
        assert_eq!(c.id, MachineId(3));
    }

    /// Edge case: idempotency key replay.
    pub(crate) async fn idempotency_key_replay(store: &dyn PoolStore) {
        let mut keyed = request("nightly");
        keyed.idempotency_key = Some("nightly-2026-01-01".into());
        let first = store
            .submit(submission(keyed.clone(), "operator"))
            .await
            .unwrap();
        assert!(!first.replayed);
        let again = store
            .submit(submission(keyed.clone(), "operator"))
            .await
            .unwrap();
        assert!(again.replayed);
        assert_eq!(again.task, first.task, "the same task, nothing new");
        let other_actor = store
            .submit(submission(keyed.clone(), "automation"))
            .await
            .unwrap();
        assert!(!other_actor.replayed, "keys belong to who submits");
        let mut changed = keyed.clone();
        changed.spec = TaskSpec::Process(ProcessSpec::new("false"));
        assert!(matches!(
            store.submit(submission(changed, "operator")).await,
            Err(StoreError::Conflict(_))
        ));
        let plain = store
            .submit(submission(request("nightly"), "operator"))
            .await
            .unwrap();
        assert!(!plain.replayed);
        let all = store
            .tasks(TaskQuery {
                active_only: false,
                before: None,
                limit: 10,
            })
            .await
            .unwrap();
        assert_eq!(
            all.iter().map(|task| task.id.0).collect::<Vec<_>>(),
            vec![3, 2, 1],
            "newest first"
        );
    }

    pub(crate) async fn commits_are_all_or_nothing(store: &dyn PoolStore) {
        let machine = joined(store, 1, "a", NOW).await;
        let task = submitted(store, "t", 500).await;
        let changes = pass(store, task.id, NOW).await.unwrap();
        // Someone else touched the machine meanwhile.
        store
            .update_machine(machine.touched(), machine.version)
            .await
            .unwrap();
        assert!(matches!(
            store.commit(changes).await,
            Err(StoreError::Conflict(_))
        ));
        assert_eq!(
            store.task(task.id).await.unwrap().unwrap(),
            task,
            "the task was not written either"
        );
        assert!(store.attempts(task.id).await.unwrap().is_empty());
        assert!(store.active_attempts().await.unwrap().is_empty());

        // Written once, the same new attempt cannot be created twice.
        let changes = pass(store, task.id, NOW).await.unwrap();
        store.commit(changes.clone()).await.unwrap();
        assert!(matches!(
            store.commit(changes).await,
            Err(StoreError::Conflict(_))
        ));
        let active = store.active_attempts().await.unwrap();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].state, AttemptState::Reserved);
    }

    pub(crate) async fn tasks_and_attempts_are_listed(store: &dyn PoolStore) {
        let timing = Timing::default();
        joined(store, 1, "a", NOW).await;
        let mut ids = Vec::new();
        for index in 0..5 {
            ids.push(submitted(store, &format!("t{index}"), 100).await.id);
        }
        // Run the second one to the end.
        store
            .commit(pass(store, ids[1], NOW).await.unwrap())
            .await
            .unwrap();
        let task = store.task(ids[1]).await.unwrap().unwrap();
        let attempt = store.attempts(ids[1]).await.unwrap().remove(0);
        let (task2, attempt2) = lifecycle::dispatch(&task, &attempt, NOW, &timing).unwrap();
        let lifecycle::Start::Run(task3, attempt3) = lifecycle::start(
            &task2,
            &attempt2,
            &attempt2.reference(),
            attempt2.incarnation,
            NOW,
            &timing,
        )
        .unwrap() else {
            panic!("not started")
        };
        // Each step is its own commit, as the server makes them.
        store
            .commit(
                Changes::new()
                    .task(task2.clone(), task.version)
                    .attempt(attempt2.clone()),
            )
            .await
            .unwrap();
        store
            .commit(
                Changes::new()
                    .task(task3.clone(), task2.version)
                    .attempt(attempt3.clone()),
            )
            .await
            .unwrap();
        let (task4, attempt4) = lifecycle::finish(
            &task3,
            &attempt3,
            &attempt3.reference(),
            attempt3.incarnation,
            &Outcome::Succeeded { exit_code: Some(0) },
            NOW + 5,
        )
        .unwrap();
        store
            .commit(
                Changes::new()
                    .task(task4.clone(), task3.version)
                    .attempt(attempt4),
            )
            .await
            .unwrap();
        assert_eq!(task4.state, TaskState::Succeeded);
        assert!(store.active_attempts().await.unwrap().is_empty());

        let active = store
            .tasks(TaskQuery {
                active_only: true,
                before: None,
                limit: 10,
            })
            .await
            .unwrap();
        assert_eq!(
            active.iter().map(|task| task.id).collect::<Vec<_>>(),
            vec![ids[4], ids[3], ids[2], ids[0]]
        );
        let page = store
            .tasks(TaskQuery {
                active_only: false,
                before: Some(ids[3]),
                limit: 2,
            })
            .await
            .unwrap();
        assert_eq!(
            page.iter().map(|task| task.id).collect::<Vec<_>>(),
            vec![ids[2], ids[1]]
        );
        assert!(store
            .tasks(TaskQuery {
                active_only: false,
                before: Some(ids[0]),
                limit: 10,
            })
            .await
            .unwrap()
            .is_empty());
    }

    pub(crate) async fn logs_are_bounded(store: &dyn PoolStore) {
        joined(store, 1, "a", NOW).await;
        let task = submitted(store, "t", 100).await;
        let first = AttemptKey {
            task: task.id,
            generation: 1,
        };
        let chunk = |seq: u64, text: &str| LogChunk {
            seq,
            stream: LogStream::Stdout,
            received_unix: NOW,
            text: text.to_string(),
        };
        assert!(matches!(
            store.append_log(first, chunk(1, "x"), 100).await,
            Err(StoreError::NotFound(_))
        ));
        store
            .commit(pass(store, task.id, NOW).await.unwrap())
            .await
            .unwrap();
        assert!(store.append_log(first, chunk(1, "aaaa"), 10).await.unwrap());
        assert!(
            !store.append_log(first, chunk(1, "aaaa"), 10).await.unwrap(),
            "a resend is ignored"
        );
        assert!(store.append_log(first, chunk(2, "bbbb"), 10).await.unwrap());
        assert!(
            !store.append_log(first, chunk(2, "zz"), 10).await.unwrap(),
            "numbers only grow"
        );
        // 4 + 4 + 4 > 10: the oldest goes.
        assert!(store.append_log(first, chunk(3, "cccc"), 10).await.unwrap());
        let all = store.logs(task.id, None, 100).await.unwrap();
        assert_eq!(
            all.iter()
                .map(|(_, chunk)| chunk.text.as_str())
                .collect::<Vec<_>>(),
            vec!["bbbb", "cccc"]
        );
        // A chunk larger than the limit stays, alone.
        assert!(store
            .append_log(first, chunk(4, &"d".repeat(20)), 10)
            .await
            .unwrap());
        let all = store.logs(task.id, None, 100).await.unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].0, first);
        // Even a dropped number is never taken again.
        assert!(!store
            .append_log(first, chunk(3, "cccc"), 100)
            .await
            .unwrap());

        // Reading on from a cursor, across attempts.
        store.append_log(first, chunk(5, "e"), 1000).await.unwrap();
        store.append_log(first, chunk(6, "f"), 1000).await.unwrap();
        let read = store
            .logs(
                task.id,
                Some(LogCursor {
                    generation: 1,
                    seq: 4,
                }),
                1,
            )
            .await
            .unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].1.text, "e");
        let rest = store
            .logs(
                task.id,
                Some(LogCursor {
                    generation: 1,
                    seq: 5,
                }),
                10,
            )
            .await
            .unwrap();
        assert_eq!(rest.len(), 1);
        assert!(store
            .logs(
                task.id,
                Some(LogCursor {
                    generation: u32::MAX,
                    seq: u64::MAX,
                }),
                10
            )
            .await
            .unwrap()
            .is_empty());
        assert!(store.logs(TaskId(99), None, 10).await.unwrap().is_empty());
    }

    /// A2: two concurrent scheduling passes over one free slot; exactly one
    /// reservation wins, whether they place the same task or two tasks.
    pub(crate) async fn acceptance_a2_double_booking(store: Arc<dyn PoolStore>) {
        // Four cores: room for exactly one task of 3000 millicores.
        joined(&*store, 1, "only", NOW).await;
        let a = submitted(&*store, "a", 3000).await;
        let b = submitted(&*store, "b", 3000).await;
        let c = submitted(&*store, "c", 3000).await;
        for (first, second) in [(a.id, a.id), (b.id, c.id)] {
            let barrier = Arc::new(tokio::sync::Barrier::new(2));
            let race = |task: TaskId| {
                let store = store.clone();
                let barrier = barrier.clone();
                tokio::spawn(async move {
                    let changes = pass(&*store, task, NOW).await;
                    // Both passes decide from the same view before either
                    // writes.
                    barrier.wait().await;
                    match changes {
                        Some(changes) => store.commit(changes).await,
                        None => Err(StoreError::NotFound("no placement".into())),
                    }
                })
            };
            let one = race(first);
            let two = race(second);
            let results = [one.await.unwrap(), two.await.unwrap()];
            let wins = results.iter().filter(|result| result.is_ok()).count();
            assert_eq!(wins, 1, "exactly one reservation wins: {results:?}");
            assert!(results
                .iter()
                .any(|result| matches!(result, Err(StoreError::Conflict(_)))));
            let held = store.active_attempts().await.unwrap();
            assert_eq!(held.len(), 1, "one slot, one reservation");
            let winner = held[0].task;
            for task in [first, second] {
                if task != winner {
                    let loser = store.task(task).await.unwrap().unwrap();
                    assert_eq!(loser.state, TaskState::Queued, "the loser wrote nothing");
                    assert_eq!(loser.generation, 0);
                    assert!(
                        pass(&*store, task, NOW).await.is_none(),
                        "and its next pass finds no room"
                    );
                }
            }
            // Release the slot for the next round.
            let task = store.task(winner).await.unwrap().unwrap();
            let (after, attempt) = lifecycle::cancel(&task, Some(&held[0]), NOW).unwrap();
            let mut changes = Changes::new().task(after, task.version);
            if let Some(attempt) = attempt {
                changes = changes.attempt(attempt);
            }
            store.commit(changes).await.unwrap();
            assert!(store.active_attempts().await.unwrap().is_empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_that_hold_nothing_are_seen() {
        let (a, b): (&[u8], &[u8]) = (b"a", b"b");
        assert!(inverted(Bound::Included(b), Bound::Included(a)));
        assert!(inverted(Bound::Excluded(a), Bound::Excluded(a)));
        assert!(!inverted(Bound::Excluded(a), Bound::Included(a)));
        assert!(!inverted(Bound::Included(a), Bound::Unbounded));
        assert!(within(a, Bound::Included(a), Bound::Excluded(b)));
        assert!(!within(b, Bound::Included(a), Bound::Excluded(b)));
        assert!(within(b, Bound::Unbounded, Bound::Unbounded));
    }

    #[test]
    fn keys_sort_as_their_numbers() {
        assert!(number_key(255) < number_key(256));
        assert!(attempt_key(TaskId(1), 300) < attempt_key(TaskId(2), 0));
        assert!(log_key(TaskId(1), 1, u64::MAX) < log_key(TaskId(1), 2, 0));
        assert_ne!(idempotency_key("ab", "c"), idempotency_key("a", "bc"));
        assert_eq!(Table::ALL.len(), 33);
        let names: std::collections::BTreeSet<_> = Table::ALL.iter().map(|t| t.name()).collect();
        assert_eq!(names.len(), Table::ALL.len());
        // The pool's tables, then the platform's; none takes the name of
        // the state, audit or health tables.
        assert_eq!(
            names
                .iter()
                .filter(|name| name.starts_with("pool_"))
                .count(),
            15
        );
        assert_eq!(
            names
                .iter()
                .filter(|name| name.starts_with("comms_"))
                .count(),
            8
        );
        assert!(names
            .iter()
            .all(|name| !["state", "audit", "health"].contains(name)));
    }
}
