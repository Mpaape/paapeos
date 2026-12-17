# The core in one page

Start here before you build a feature. This page is the shortest path from
"I cloned paapeOS" to "I know where my feature goes and what proves it
works". It links to the long pages for the details. [Português](the-core-in-one-page.pt-BR.md).

## The idea in three sentences

1. **The kernel decides; everything else translates.** `paapeos-core` holds
   the types and the rules (pure functions, no I/O), `paapeos-app` holds
   the use cases that compose them, and every other crate translates
   between the kernel and the outside world: HTTP, a database, a mail
   server, a terminal.
2. **The outside world is behind ports.** A port is a Rust trait in
   `paapeos_core::ports` (`ClusterProvider`, `AuditLog`, `Channel`,
   `OutboxStore`...). An adapter implements it. The kernel never names a
   product or a transport.
3. **Every front end draws the same screens.** The kernel builds each
   screen as generic blocks, already translated; the web, the terminal and
   any phone or desktop app only draw blocks and send back the commands
   the blocks carry.

```mermaid
flowchart LR
    fe["Front ends<br/>web · paapeos · your app"] -- HTTP --> web["paapeos-web<br/>routes · auth · MCP"]
    web --> app["paapeos-app<br/>use cases · screens"]
    app --> core["paapeos-core<br/>types · rules · ports"]
    prov["paapeos-providers<br/>adapters"] -. implements ports .-> core
    store["paapeos-store<br/>redb"] -. implements ports .-> core
    paaped(["paaped<br/>wires it at start"]) --> web & app & prov & store
```

## The six things to know

| Thing | Where | What it is |
|---|---|---|
| `Section<T>` | `paapeos_core::Section` | Every piece of data is `NotConfigured`, `Ready(T)` or `Failed(why)`. Never a default value: nothing is mocked. |
| A port | `paapeos_core::ports` | A trait the kernel needs from outside. Async, `Send + Sync`, errors as `ProviderError` with a kind. |
| A use case | `paapeos_app` | A struct over ports (`Pool`, `Apps`, `Comms`...) with one method per thing a person or program does. It checks the role and writes the audit log: a refusal once, an action as `requested` before anything changes, then its result. |
| A screen | `paapeos_core::presentation::ui` | `Screen { module, title, blocks }`: hero, table, cards, notice, form, log. Cells may carry a `Command` (a button). Built in `paapeos_app::screens`, translated with `locales/*.toml`. |
| A route | `paapeos_web::routes::catalog()` | Declared once with its access (`public`, `read`, `act`, `machine`). The router, `/api/v1/routes`, the docs test and the CLI parity test all read the catalog. |
| A setting | `paapeos_core::config` (or the edge that owns it) | A `[section]` of the configuration file, off by default for anything new, checked by `paaped --check`. |

## Build an independent feature: the recipe

Follow the layers inside out. Each step compiles and is a small commit.
The communications layer ([ADR 18](../adr/0018-communications.md)) was
built exactly this way; its files are given as the example.

1. **Write down the decision.** An ADR in `docs/adr/` (copy `template.md`)
   with the context, the decision, the threat model if it talks to the
   outside, and the defaults you chose. *Example:* `docs/adr/0018-communications.md`.
2. **Types and rules in the core.** Plain data with `serde`, a `validate()`
   that refuses what is wrong, decisions as pure functions with tests. Enums
   that a newer server may extend get `#[non_exhaustive]` and an `Unknown`
   variant read with `#[serde(other)]`. *Example:* `crates/paapeos-core/src/comms/`.
3. **The port.** A trait in `paapeos_core::ports` for each thing you need
   from outside (a store, a service). *Example:* `Channel`, `OutboxStore`.
4. **The store, if the feature keeps state.** Records in
   `crates/paapeos-store/src/<feature>.rs` over the `Tables` layer, so the
   redb file and the memory store share one implementation; every write is
   one transaction; a contract test run against both. Old state files gain
   the new tables when they are opened. *Example:* `crates/paapeos-store/src/comms.rs`.
5. **The adapters.** One module per outside system in `paapeos-providers`,
   with every answer treated as hostile: time limits, size limits, cleaned
   text. Tests against local servers, never the internet. *Example:*
   `crates/paapeos-providers/src/comms/`.
6. **The use case.** A struct in `paapeos-app` over the ports, with roles
   and audit. Tests with the memory store and a `ManualClock`. *Example:*
   `crates/paapeos-app/src/comms/`.
7. **The setting and the wiring.** A `[feature]` section, `enabled = false`
   by default, checked by `paaped --check`; `paaped` builds the use case only
   when it is on and hands it to `Service` (`with_<feature>`). *Example:*
   `[comms]` in `crates/paapeos-core/src/config.rs` and `crates/paaped/src/main.rs`.
8. **The API, the CLI and MCP.** Routes in the catalog, bodies in
   `paapeos_core::api::<feature>`, a client method, a `paapeos` command, MCP
   tools if an agent should use it. *Example:* `crates/paapeos-web/src/controllers/comms.rs`,
   `crates/paapeos-client/src/comms.rs`, `crates/paapeos-cli/src/comms.rs`.
9. **A screen, if people should see it.** Blocks in `paapeos_app::screens`;
   every front end draws them with no change. Buttons are `Command`s that
   front ends send to `POST /api/v1/commands`.
10. **Texts, docs, changelog.** Every text a person reads in
    `locales/en.toml`, `es.toml` and `pt.toml`; a tutorial, a how-to and the
    reference; a `CHANGELOG.md` entry.
11. **End-to-end test, if it crosses processes.** `crates/paaped/tests/`
    starts the real server. *Example:* `crates/paaped/tests/comms_end_to_end.rs`.

## The guardrails that tell you what you forgot

You do not need to remember the checklist: tests fail when a piece is
missing.

| You forgot | What fails |
|---|---|
| A route's row in `docs/reference/api.md` | `paapeos-web` `tests/api_reference.rs` |
| A CLI command for a route, or its docs | `paapeos-cli` `tests/parity.rs` |
| An MCP tool's row in `docs/reference/mcp.md` | `paapeos-web` `mcp::tests` |
| A text in one of the three languages | the i18n test in `paapeos-core` |
| A doc comment on a public item | `missing_docs = "deny"` in every crate |
| A broken link in rustdoc | `cargo doc` with `-D warnings` |
| The example configuration | `paaped` `settings::tests` |

Run the four checks before you push (`AGENTS.md`): `cargo fmt`, `clippy`,
`test`, `doc`.

## Rules you must not break

- Rust only; no product name in the core; nothing mocked; nothing private
  in the repository (`example.org`, `192.0.2.0/24`). See `AGENTS.md`.
- An action is audited before it changes anything, and a refusal is
  audited too.
- Secrets are read from files, kept in types whose `Debug` hides them, and
  never reach a log, an answer or the audit log.
- A new feature is off by default: a server without its section behaves
  as before.

## Read next

- [Architecture](architecture.md): the hexagon, a request end to end.
- [UI in blocks](ui-blocks.md) and the [blocks reference](../reference/blocks.md).
- [Build a client app](../how-to/build-a-client-app.md): Android, desktop, Windows, Linux.
- [Security model](security.md).
- [Your first adapter](../tutorials/first-adapter.md).
