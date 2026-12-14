# paapeos-app

The use cases of paapeOS: what each module shows, built from the configured
providers, and the screens that present it.

## Place in the architecture

`paapeos-app` sits between the inbound adapters (`paapeos-web`,
`paapeos-client` and the `paapeos` command) and the ports of `paapeos-core`.
It depends on the ports only, never on a concrete adapter, and knows nothing
about HTTP or HTML.

```text
paapeos-web ──> paapeos-app ──> paapeos-core (ports) <── paapeos-providers
```

- `Service` holds one method per module (`overview`, `infra`, `storage`,
  `network`, `monitoring`, `media`, `code`, `machine_learning`, `vault`,
  `apps`, `agents`, `services`) plus the audited `restart` action. Each
  method asks its providers concurrently, with a time limit, and returns
  every part as a `Section`: ready, failed with a reason, or not configured.
- The aggregates (`Overview`, `Infra`, `Storage`...) are serializable: the
  JSON API sends them as they are, and Rust clients read them back into the
  same types.
- `screens` turns each aggregate into a translated `Screen` of generic blocks
  that every front end draws (the web interface as HTML, the terminal
  interface as text).

## Example

```rust
use paapeos_app::{Providers, Service};
use std::time::Duration;

fn main() -> Result<(), std::io::Error> {
    // No provider is configured: every section is "not configured".
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_secs(3));
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let storage = runtime.block_on(service.storage());
    assert!(!storage.filesystems.is_configured());
    Ok(())
}
```

See [the architecture](../../docs/explanation/architecture.md) for how a
request flows through the layers.
