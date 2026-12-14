# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `ProviderError` has the variants `Timeout`, `Unauthorized`, `NotFound` and `Unsupported`, besides `Unreachable` and `Invalid`, with `kind()`, `message()` and `is_transient()`. HTTP 401/403 become `Unauthorized`, 404 `NotFound`, timeouts `Timeout`.
- Every model, service-registry and screen type of `paapeos-core` (`Section`, `Machine`, `Screen`, `Block`, `Card`...) implements `Deserialize` as well as `Serialize`, so a Rust client reads the JSON API into the same types. Tests check that every screen survives a JSON round trip.
- Write and state ports for the next release, as documented interfaces with no implementation yet: `WorkloadControl::restart`, `StateStore` (get, put, delete, keys) and `AuditLog` (record, recent), with the model types `WorkloadRef` and `AuditEvent`.
- `paapeos_core::async_trait` re-exports the attribute the port traits use.
- `[workspace.lints]`: `missing_docs` is denied, `unsafe_code` forbidden, and broken intra-doc links, bare URLs, invalid HTML and code-block attributes and missing crate docs are errors for rustdoc; clippy denies missing `# Errors` and `# Panics` sections. Every public item of `paapeos-core` is documented, with doc-tests for the main types and every port; the other crates allow missing docs until they are documented.
- CI builds the documentation with warnings as errors, and checks the workspace on the minimum supported Rust.
- `paapeos-store`, the internal database: an audit log, the health history of every service and small key-value state, on one [redb](https://www.redb.org) file (`[state] path`) or in memory when no path is set. `[state] history_days` (7) and `sample_seconds` (60) set how much history is kept and how often it is sampled.
- Domain types for access and actions: `Role` (`viewer`, `operator`), `Principal`, `WorkloadKind` (`Deployment`, `StatefulSet`, `DaemonSet`), `HealthSample`, `AuditOutcome::Requested`, `WorkloadRef::is_cluster_name`, and `model::time` for RFC 3339 timestamps.
- The `HealthHistory` port, and `Providers::control` for the `WorkloadControl` port.
- `[actions] restart_namespaces`: the namespaces whose workloads an operator may restart. Empty by default, which keeps restarting off.
- `Cell::Command`, a screen cell that asks for an action (`Command::RestartWorkload`).
- The Kubernetes adapter restarts Deployments, StatefulSets and DaemonSets the way `kubectl rollout restart` does: it patches the pod template's `kubectl.kubernetes.io/restartedAt` annotation. It needs the `patch` verb in the allowed namespaces.
- `Service::restart` audits every restart: a refusal (not an operator, a namespace that is not allowed, an invalid name, nothing that can restart) as one event; an attempt as a `requested` event written before anything changes, then its result. An action that cannot be recorded is not carried out. `Service::audit` lists the log.
- `Service::sample_health` stores the health of every service once per cycle and prunes what is older than the retention; `Service::history` reads it back.
- The Infra screen has a restart button on each workload the caller may restart: only for an operator, and only in an allowed namespace.
- `OptionError` and `I18nError` replace `String` errors in `ServiceEntry::{string, boolean, strings}` and `I18n::load`.

### Changed

- `paapeos-core` is split into the domain (`model`, `ports`, `service`, `section`, `config`) and `presentation` (`ui`, `i18n`, `format`), with a one-way boundary ([ADR 3](docs/adr/0003-core-as-a-stable-api.md)). `paapeos_core::ui` is now `paapeos_core::presentation::ui`, and so on.
- Translation keys left the domain enums: `Health` and `Module` get theirs from the `presentation::i18n::TextKey` trait.
- Web and HTTP concerns left the core: page paths are in `paapeos_web::routes::page_path`, the `Accept-Language` parser is in `paapeos-web`, `[server]` is read by `paapeos_web::ServerSettings` and `[http]` by `paapeos_providers::http::HttpSettings`. The configuration file keeps the same keys.
- Sizes in bytes are `u64` everywhere in the model (`Machine`, `Filesystem`, `Volume`); the JSON API sends them as integers. `format::bytes` takes a `u64`.
- `AdapterInfo` holds owned strings instead of `&'static str`, so it can be deserialized.
- A card that leads to another module carries `Card::module` instead of a hard-coded path.
- Public enums that are expected to grow are `#[non_exhaustive]`: the error types, `Block`, `Cell`, `CardStyle`, `Tone`, `Capability`, `AppSource` and `Lang`.
- The minimum supported Rust (`rust-version`) is 1.90, what the locked dependencies (redb 5) require; it was wrongly 1.80.
- `WorkloadControl::restart` takes the workload's kind as well as its namespace and name.
- `config.example.toml` and `deploy/kubernetes/config.toml` declare every service as `[[services]]`.

### Fixed

- `format::percent` shows `–` for `NaN` instead of `NaN%`, and the Prometheus adapter treats `NaN` and infinite samples as missing values.

### Deprecated

- The `[providers]` section of the configuration file. It still works: `paapeos_providers::legacy` turns each block into the equivalent `[[services]]` entry and `paaped` logs a warning.
