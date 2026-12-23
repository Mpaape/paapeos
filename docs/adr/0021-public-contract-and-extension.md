# 21. A public contract that does not break silently, and extension by a separate process

Date: 2026-12-17. Status: proposed, amended by
[ADR 67](0067-apps-live-in-repositories-of-their-own.md): an app lives in a
repository of its own, which `paapeos app new` starts whole.

## Context

paapeOS should be extended by people who never open this repository: an
app for a service nobody here runs, a front end for a device nobody here
owns, an agent that reads the lab. They build against what paapeOS exposes
and upgrade paapeOS on their own schedule. Today nothing says which of the
server's surfaces they may rely on, what a release may change in them, or
how a client learns what a server can do. A field renamed in a core type
changes the JSON of every route that serves it, and nothing fails until a
stranger's program does.

The pieces exist: the route catalog is the single source of the HTTP API
(ADR 3), screens are blocks with an `Unknown` fallback (ADR 19), apps speak
`paapeos-app/1` (ADR 14), agents speak the agent protocol (ADR 10), MCP is
plain HTTP (ADR 8). What is missing is the rule that binds them, and the
machinery that enforces it.

## Decision

1. **The public contract is these, and only these:**

   | Surface | Where it is described |
   |---|---|
   | HTTP under `/api/v1/` | [api.md](../reference/api.md), [pool-api.md](../reference/pool-api.md) |
   | The app protocol `paapeos-app/1` and the app manifest (`manifest_version = 1`) | [app-manifest.md](../reference/app-manifest.md) |
   | The JSON of screen blocks, events, sections and the error envelope | [blocks.md](../reference/blocks.md), `GET /api/v1/schema` |
   | The agent protocol | [pool-api.md](../reference/pool-api.md), [agent.md](../reference/agent.md) |
   | MCP at `/mcp` | [mcp.md](../reference/mcp.md) |
   | The app SDK, the crate `paapeos-app-sdk` | its documentation |

   Everything else is internal and may change in any release: the HTML
   pages and their forms, the Rust API of every other crate (`paapeos-core`
   included), the state file, the configuration's internal layout beyond
   [configuration.md](../reference/configuration.md), the command line's
   text output (its `--json` output follows the API it prints).

2. **Within v1, only additive changes.** A release may add a route, an
   optional field, an optional parameter, a block, a cell, an event kind,
   a refusal kind or any other variant of an enumeration that has an
   `Unknown` fallback. It may not remove or rename a field, make an optional
   field required, change a field's type or meaning, or remove a variant.
   A reader ignores fields it does not know and reads variants it does not
   know as `Unknown`.

3. **Removal is announced first.** Something of the contract can be removed
   only after it was deprecated for two minor versions: deprecated in
   0.11, removed in 0.13 at the earliest. While deprecated, the route
   answers with `Deprecation: true`, `Paapeos-Deprecated-Since: <version>`,
   `Paapeos-Removed-In: <version>` and a `Link` with `rel="deprecation"` to
   the compatibility reference. There is no `Sunset` header: releases have
   no dates known in advance, and RFC 9745's date form needs one. The route catalog carries the deprecation, so
   `/api/v1/routes` and the reference say it too. Breaking more than that is
   `/api/v2/`, served next to v1 for the same two minor versions.

4. **Clients decide by feature, not by version number.**
   `GET /api/v1/version` answers `api` (the major version of the contract,
   `1`), `min_client` (the oldest client version this server still serves
   in full) and `features` (words such as `pool`, `apps`, `events`,
   `schema`, `docs`). A client checks the feature it needs; it refuses to
   work with a server only when `api` is not its own or its version is
   below `min_client`, and then says so as an `incompatible` error
   (`ClientError::Incompatible`) instead of a confusing decode error.

5. **The contract is derived and checked, not hand-written.** The JSON
   Schema of blocks, events, sections and the error envelope is derived from
   the core's types (`schemars`) and served at `GET /api/v1/schema`. A
   snapshot of it is in the repository (`schema/api-v1.schema.json`), and a
   test fails when the derived schema is not an additive change of the
   snapshot. The reference pages are embedded in the binaries and served at
   `GET /api/v1/docs/{slug}`, as MCP resources and by `paapeos docs`, so the
   documentation a program reads is the one of the server it talks to.

6. **Extension is a separate process over HTTP.** An extension is a
   program of its own, in any language, that speaks the app protocol: it
   runs where its owner wants, crashes alone, and is granted, audited and
   sanitised by the core (ADR 14). The SDK makes this easy in Rust: the
   protocol's types, the secret check, an optional router and an event
   cursor; `paapeos app new`, `validate` and `check` make it easy to start
   and to test. Code loaded into the server's process (dynamic libraries,
   scripts) is not an extension mechanism. WebAssembly may come later, as
   another transport of the same `AppClient` port: the same manifest, the
   same protocol terms, the same grants.

## Consequences

- An app, a front end or an agent written today keeps working across
  0.x releases of v1; a breaking change costs a deprecation, two releases
  and a test that says so.
- Every change to a core type that is served in JSON now shows in a
  snapshot diff. Adding a field is a one-line refresh of the snapshot;
  removing one fails the test and needs a deprecation.
- The Rust API of `paapeos-core` is not public. The SDK re-exports what an
  app needs, so the SDK can keep its own promises while the core moves.
- Features are words the server announces; a new one costs a line in the
  version route, and a client that needs it must check it.
- The agent protocol and MCP are covered by their own acceptance tests
  (`pool_*.rs`, the MCP tests), not by the schema: their messages are not
  derived from the screen types.

## Alternatives

- **Version numbers decide.** Rejected: every client would carry a table
  of which version added what, and a server built from a branch lies.
- **Hand-written JSON Schema.** Rejected for the core's types: it drifts
  from the code. The app manifest keeps its hand-written schema for editors
  (`schema/app-manifest.schema.json`), checked against the parser by its
  own tests.
- **Plugins in the server's process** (dynamic libraries, a scripting
  language). Rejected: one bad plugin takes the server down, and a plugin
  sees everything the server sees. A process boundary is the trust
  boundary ADR 14 already defends.
- **Semantic versioning of every crate as the contract.** Rejected: the
  crates are not published and change shape often; the wire is what
  strangers build against.
