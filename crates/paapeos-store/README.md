# paapeos-store

paapeOS's own state: the audit log of every action, the health history of
every service and small key-value state.

## Place in the architecture

`paapeos-store` is an outbound adapter, like `paapeos-providers`, but for
state that paapeOS keeps itself rather than reads from a service. It
implements three ports of `paapeos-core` (`StateStore`, `AuditLog`,
`HealthHistory`) with two stores:

- `RedbStore` keeps everything in one [redb](https://www.redb.org) file, an
  embedded, crash-safe database written in Rust. It is what `[state] path`
  selects. The file is locked by one process at a time.
- `MemoryStore` keeps everything in memory and forgets it on restart. It is
  used when no path is configured, and in tests.

`open` picks one from the `[state]` section (`StateSettings`).

## Example

```rust
use paapeos_core::model::{AuditEvent, AuditOutcome};
use paapeos_store::{open, StateSettings};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    runtime.block_on(async {
        let store = open(&StateSettings::default())?;
        let event = AuditEvent {
            at: "2026-01-01T00:00:00Z".into(),
            actor: "phone".into(),
            action: "workload.restart".into(),
            target: "Deployment web/site".into(),
            outcome: AuditOutcome::Succeeded,
        };
        store.audit.record(event.clone()).await?;
        assert_eq!(store.audit.recent(10).await?, vec![event]);
        Ok::<(), Box<dyn std::error::Error>>(())
    })
}
```

See [the security model](../../docs/explanation/security.md) for what the
audit log records and why an action is refused when it cannot be recorded.
