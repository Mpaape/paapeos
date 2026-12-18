# paapeos-core

The kernel of paapeOS: the domain model, the ports every adapter implements,
the configuration file, and the presentation contract (screens as generic
blocks, translations, number formatting). It performs no I/O.

## Place in the architecture

`paapeos-core` is the centre of the hexagon. Every other crate depends on it;
it depends on none of them, and only on `serde`, `toml`, `thiserror` and
`async-trait`.

```text
paapeos-web, paapeos-cli ──> paapeos-app ──> paapeos-core <── paapeos-providers, paapeos-store
```

The crate has two halves with a one-way boundary between them
([ADR 3](../../docs/adr/0003-core-as-a-stable-api.md)):

- the **domain**: `model` (machines, workloads, alerts, health...), `ports`
  (one small trait per capability, such as `MachineProvider` or
  `WorkloadControl`), `service` (the service registry's types and
  capabilities), `section` (ready, failed or not configured), `api` (what
  each module of the JSON API answers: `Overview`, `Infra`, `Media`...) and `config`
  (the kernel's part of the configuration file). It knows nothing about
  languages, HTML or HTTP.
- the **presentation**: `presentation::ui` (a screen is a list of generic
  blocks: cards, tables, meters, facts, notices), `presentation::i18n` (the
  texts of `locales/{en,es,pt}.toml`) and `presentation::format`. It depends
  on the domain, never the other way round.

Beside the two halves, `stack` holds the one thing every program shares
about how it runs: the stack its work gets, eight mebibytes on every
system (Windows gives a program's first thread one).

## Example

```rust
use paapeos_core::config::Config;
use paapeos_core::model::Health;
use paapeos_core::Section;

fn main() -> Result<(), paapeos_core::config::ConfigError> {
    let config = Config::from_toml(r#"
        [[services]]
        id = "metrics"
        adapter = "prometheus"
        url = "http://prometheus.homelab.example:9090"
    "#)?;
    assert_eq!(config.services[0].adapter, "prometheus");

    // Health only ever gets worse when combined.
    assert_eq!(Health::Up.worst(Health::Degraded), Health::Degraded);

    // A section never invents data.
    let disks: Section<Vec<u64>> = Section::Failed("prometheus: HTTP 502".into());
    assert!(disks.ready().is_none());
    Ok(())
}
```

How to write a new adapter against these ports is the subject of
[the first adapter tutorial](../../docs/tutorials/first-adapter.md).
