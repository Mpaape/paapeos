//! The operations of the catalog's calls, and their idempotency keys.
//!
//! Kept in memory: an operation answers while the server runs and for a
//! day after it ends. The audit log, which every event of a run is written
//! to with the operation's id, is the durable record (ADR 23).

use paapeos_core::api::actions::{Operation, OperationId, OperationState};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

/// How long an operation is kept after it ended.
pub const KEPT_SECONDS: u64 = 24 * 3600;
/// Most operations kept; the oldest ended ones go first.
pub const KEPT_MAX: usize = 10_000;
/// Most bytes of an `Idempotency-Key`.
pub const KEY_MAX: usize = 128;

/// What [`Operations::begin`] found.
#[derive(Debug, Clone, PartialEq)]
pub enum Begun {
    /// A new operation, `requested`.
    New(Operation),
    /// The same caller sent the same key for the same call: its operation.
    Replayed(Operation),
    /// The same caller sent the same key for another call.
    Conflict,
}

#[derive(Default)]
struct Book {
    operations: BTreeMap<OperationId, Operation>,
    /// `(actor, key)` to the operation and what was called.
    keys: HashMap<(String, String), (OperationId, String)>,
    /// Which began after which: many may begin in one second.
    order: HashMap<OperationId, u64>,
    begun: u64,
}

/// The operations, by id.
#[derive(Default)]
pub struct Operations {
    book: Mutex<Book>,
}

/// What a call is, for comparing two calls with the same key: the action
/// and its arguments, in a canonical order.
#[must_use]
pub fn fingerprint(action: &str, arguments: &Map<String, Value>) -> String {
    let sorted: BTreeMap<&String, &Value> = arguments.iter().collect();
    let text = format!(
        "{action} {}",
        serde_json::to_string(&sorted).unwrap_or_default()
    );
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether `key` may be an `Idempotency-Key`: 1 to [`KEY_MAX`] visible
/// ASCII characters.
#[must_use]
pub fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= KEY_MAX && key.bytes().all(|b| b.is_ascii_graphic())
}

fn new_id() -> OperationId {
    let mut bytes = [0u8; 8];
    if getrandom::fill(&mut bytes).is_err() {
        // Without randomness, the clock and a counter still keep ids apart.
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or_default();
        bytes = (nanos ^ NEXT.fetch_add(1, Ordering::Relaxed)).to_be_bytes();
    }
    OperationId(format!(
        "op-{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    ))
}

impl Operations {
    /// Writes down a call of `action` by `actor` at `now`, or finds the
    /// one the same `key` started. Atomic: two calls with the same key at
    /// the same time start one operation.
    pub fn begin(
        &self,
        actor: &str,
        action: &str,
        arguments: &Map<String, Value>,
        key: Option<&str>,
        now: u64,
    ) -> Begun {
        let mut book = self.lock();
        forget_old(&mut book, now);
        let print = fingerprint(action, arguments);
        if let Some(key) = key {
            let entry = (actor.to_string(), key.to_string());
            if let Some((id, called)) = book.keys.get(&entry) {
                if *called != print {
                    return Begun::Conflict;
                }
                if let Some(operation) = book.operations.get(id) {
                    return Begun::Replayed(operation.clone());
                }
            }
        }
        let mut id = new_id();
        while book.operations.contains_key(&id) {
            id = new_id();
        }
        let operation = Operation {
            id: id.clone(),
            action: action.to_string(),
            actor: actor.to_string(),
            state: OperationState::Requested,
            detail: None,
            result: None,
            idempotency_key: key.map(str::to_string),
            created_unix: now,
            updated_unix: now,
        };
        if let Some(key) = key {
            book.keys
                .insert((actor.to_string(), key.to_string()), (id.clone(), print));
        }
        book.begun += 1;
        let place = book.begun;
        book.order.insert(id.clone(), place);
        book.operations.insert(id, operation.clone());
        Begun::New(operation)
    }

    /// Moves the operation `id` on; the updated operation. An operation
    /// that ended never changes again.
    pub fn set(
        &self,
        id: &OperationId,
        state: OperationState,
        detail: Option<String>,
        result: Option<Value>,
        now: u64,
    ) -> Option<Operation> {
        let mut book = self.lock();
        let operation = book.operations.get_mut(id)?;
        if operation.state.is_final() {
            return Some(operation.clone());
        }
        operation.state = state;
        if detail.is_some() {
            operation.detail = detail;
        }
        if result.is_some() {
            operation.result = result;
        }
        operation.updated_unix = now;
        Some(operation.clone())
    }

    /// Lets the key of a call that changed nothing (it was refused) be
    /// used again, so a caller told to wait can send it again.
    pub fn release(&self, actor: &str, key: &str) {
        self.lock()
            .keys
            .remove(&(actor.to_string(), key.to_string()));
    }

    /// The newest `limit` operations of `actor`, newest first.
    pub fn of(&self, actor: &str, limit: usize) -> Vec<Operation> {
        let book = self.lock();
        let mut list: Vec<Operation> = book
            .operations
            .values()
            .filter(|operation| operation.actor == actor)
            .cloned()
            .collect();
        list.sort_by_key(|operation| std::cmp::Reverse(book.order.get(&operation.id)));
        list.truncate(limit);
        list
    }

    /// The operation `id`.
    pub fn get(&self, id: &OperationId) -> Option<Operation> {
        self.lock().operations.get(id).cloned()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Book> {
        self.book
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn forget_old(book: &mut Book, now: u64) {
    let old = |operation: &Operation| {
        operation.state.is_final() && now.saturating_sub(operation.updated_unix) > KEPT_SECONDS
    };
    book.operations.retain(|_, operation| !old(operation));
    while book.operations.len() >= KEPT_MAX {
        let oldest = book
            .operations
            .values()
            .filter(|operation| operation.state.is_final())
            .min_by_key(|operation| operation.updated_unix)
            .or_else(|| book.operations.values().min_by_key(|o| o.updated_unix))
            .map(|operation| operation.id.clone());
        match oldest {
            Some(id) => {
                book.operations.remove(&id);
            }
            None => break,
        }
    }
    let operations = &book.operations;
    book.keys.retain(|_, (id, _)| operations.contains_key(id));
    book.order.retain(|id, _| operations.contains_key(id));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn args(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn a_key_gives_back_its_operation_and_refuses_another_call() {
        let operations = Operations::default();
        let a = args(json!({ "task": 1, "b": true }));
        let Begun::New(first) = operations.begin("ops", "pool_cancel", &a, Some("k"), 10) else {
            panic!()
        };
        assert!(OperationId::parse(&first.id.0).is_some());
        let same = args(json!({ "b": true, "task": 1 }));
        assert_eq!(
            operations.begin("ops", "pool_cancel", &same, Some("k"), 11),
            Begun::Replayed(first.clone())
        );
        let other = args(json!({ "task": 2 }));
        assert_eq!(
            operations.begin("ops", "pool_cancel", &other, Some("k"), 12),
            Begun::Conflict
        );
        // Keys are the caller's own.
        assert!(matches!(
            operations.begin("someone", "pool_cancel", &other, Some("k"), 12),
            Begun::New(_)
        ));
        operations.release("ops", "k");
        assert!(matches!(
            operations.begin("ops", "pool_cancel", &other, Some("k"), 13),
            Begun::New(_)
        ));
    }

    #[test]
    fn the_newest_is_first_also_within_one_second() {
        let operations = Operations::default();
        let begun: Vec<OperationId> = (0..20)
            .map(
                |_| match operations.begin("ops", "x", &Map::new(), None, 7) {
                    Begun::New(operation) => operation.id,
                    other => panic!("{other:?}"),
                },
            )
            .collect();
        let read = operations.of("ops", 20).into_iter().map(|one| one.id);
        assert!(read.eq(begun.into_iter().rev()));
    }

    #[test]
    fn an_ended_operation_does_not_change_and_is_forgotten_after_a_day() {
        let operations = Operations::default();
        let Begun::New(op) = operations.begin("ops", "x", &Map::new(), None, 0) else {
            panic!()
        };
        operations.set(&op.id, OperationState::Succeeded, None, None, 1);
        let after = operations.set(&op.id, OperationState::Failed, None, None, 2);
        assert_eq!(after.unwrap().state, OperationState::Succeeded);
        operations.begin("ops", "x", &Map::new(), None, 1 + KEPT_SECONDS + 1);
        assert!(operations.get(&op.id).is_none());
    }

    #[test]
    fn keys_are_visible_ascii_and_short() {
        assert!(valid_key("restart-2026-12-17"));
        assert!(!valid_key(""));
        assert!(!valid_key("a b"));
        assert!(!valid_key(&"k".repeat(KEY_MAX + 1)));
    }
}
