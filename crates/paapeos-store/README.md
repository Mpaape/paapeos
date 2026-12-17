# paapeos-store

paapeOS's own state: the audit log of every action, the browser sessions of
people who signed in, the health history of every service, small key-value
state, and the machine pool's records.

## Place in the architecture

`paapeos-store` is an outbound adapter, like `paapeos-providers`, but for
state that paapeOS keeps itself rather than reads from a service. It
implements the ports `StateStore`, `AuditLog`, `SessionStore`,
`HealthHistory`, and the pool's `MachineRegistry` and `TaskStore` (ADR 9),
with two stores:

- `RedbStore` keeps everything in one [redb](https://www.redb.org) file, an
  embedded, crash-safe database written in Rust. It is what `[state] path`
  selects. The file is locked by one process at a time.
- `MemoryStore` keeps everything in memory and forgets it on restart. It is
  used when no path is configured, and in tests.

`open` picks one from the `[state]` section (`StateSettings`).

A session is kept as digests and what a list of sessions needs, never a
secret (ADR 12). Every write of a session names the version it was based on
and is refused, in the same transaction, when the stored session has moved
on, so two requests renewing one session cannot both win. With a file,
sessions survive a restart; in memory they end with it.

The pool's logic (enrolment tokens spent once, one machine per physical
identity, reservations written with a version check on the task, the
attempt and the machine together, bounded task output) is written once and
run by both stores, each call all or nothing. A file written by an earlier
release gains the tables it lacks when it is opened and keeps the rest (one
of 0.9.0 gains `sessions` and the pool's tables, one of 0.9.1 the pool's);
a file from a newer paapeOS, whose pool records this build cannot read, is
refused.

## Example

```rust
use paapeos_core::model::{AuditEvent, AuditOutcome};
use paapeos_store::{open, StateSettings};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    runtime.block_on(async {
        let store = open(&StateSettings::default())?;
        let event = AuditEvent {
            id: String::new(),
            via: None,
            reason: None,
            at: "2026-01-01T00:00:00Z".into(),
            actor: "phone".into(),
            action: "workload.restart".into(),
            target: "Deployment web/site".into(),
            outcome: AuditOutcome::Succeeded,
            operation: None,
        };
        store.audit.record(event.clone()).await?;
        // The log gives each event its id as it writes it.
        let written = AuditEvent { id: "1".into(), ..event };
        assert_eq!(store.audit.recent(10).await?, vec![written]);
        Ok::<(), Box<dyn std::error::Error>>(())
    })
}
```

See [the security model](../../docs/explanation/security.md) for what the
audit log records and why an action is refused when it cannot be recorded.
