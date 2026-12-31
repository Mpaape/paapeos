# Compatibility: the public contract

What a program outside this repository may rely on, what a release may
change in it, and how a client learns what a server can do. The decision
and its reasons are [ADR 21](../adr/0021-public-contract-and-extension.md).

## What is public

| Surface | Reference | Checked by |
|---|---|---|
| HTTP under `/api/v1/` | [api.md](api.md), [pool-api.md](pool-api.md) | `crates/paapeos-web/tests/api_reference.rs`, `pool_api_reference.rs` |
| The app protocol `paapeos-app/1` and the manifest (`manifest_version = 1`) | [app-manifest.md](app-manifest.md) | the manifest tests, `crates/paaped/tests/apps_end_to_end.rs` |
| The JSON of screen blocks, events, sections and the error envelope | [blocks.md](blocks.md), `GET /api/v1/schema` | `crates/paapeos-core/tests/schema_snapshot.rs` |
| The agent protocol | [pool-api.md](pool-api.md), [agent.md](agent.md) | `crates/paaped/tests/pool_*.rs` |
| MCP at `/mcp` | [mcp.md](mcp.md) | the MCP tests of `paapeos-web` |
| The app SDK, crate `paapeos-app-sdk` | its documentation (`cargo doc`) | `crates/paaped/tests/app_sdk_end_to_end.rs` |

Not public, and free to change in any release: the HTML pages and their
forms, the Rust API of every crate but the SDK (`paapeos-core` included),
the state file, and the text the command line prints (its `--json` output
is the API's JSON).

## What a release may change in v1

| Change | Allowed in v1 |
|---|---|
| A new route | yes |
| A new optional field in an answer or a body | yes |
| A new optional query parameter | yes |
| A new variant of an enumeration with an `Unknown` fallback: a block, a cell, a command, a place, an event kind, a refusal kind, a tone | yes |
| A new feature word in `/api/v1/version` | yes |
| A new system or architecture a machine may register with; a server that does not know it refuses the registration (`invalid`), so update the server before such an agent, as for `android` | yes |
| A new MCP tool or resource | yes |
| Removing or renaming a field, a route, a variant, a tool | only after deprecation, see below |
| Making an optional field required | no |
| Changing a field's type or meaning | no |

A reader of the contract must:

- ignore fields it does not know;
- read a variant it does not know as `Unknown` and draw it as nothing, a
  dash or plain text (the Rust types do this by `#[serde(other)]`);
- check a feature, not a version number, before using what the feature
  names.

## Deprecation

Something of the contract is removed only after it was deprecated for two
minor versions (deprecated in 0.11, removed in 0.13 at the earliest). The
route catalog carries the deprecation, `/api/v1/routes` lists it
(`deprecated: {since, removed_in}`), and the route answers with:

| Header | Value |
|---|---|
| `Deprecation` | `true` |
| `Paapeos-Deprecated-Since` | the version that deprecated it, such as `0.12.0` |
| `Paapeos-Removed-In` | the first version without it, at least two minor versions later |
| `Link` | `</api/v1/docs/compatibility>; rel="deprecation"` |

A change that cannot wait is `/api/v2/`, served next to v1 for the same two
minor versions.

## Version and features

`GET /api/v1/version`, public:

```json
{
  "name": "paapeos",
  "version": "0.12.0",
  "api": 1,
  "min_client": "0.10.0",
  "features": ["app_field_many", "app_field_when", "app_fields", "app_marks", "app_places", "apps", "comms", "docs", "events", "mcp", "pool", "schema", "second_factor", "sections"],
  "android": "0.12.0"
}
```

| Field | Meaning |
|---|---|
| `version` | the server's own version; for people, not for decisions |
| `api` | the major version of the contract; `1` while routes live under `/api/v1/` |
| `min_client` | the oldest `paapeos-client` (and CLI) this server serves in full |
| `features` | words for what this server can do; a client checks the one it needs |
| `android` | the version of the Android client that `/get/android` hands out, which an older one tells its user before anybody signs in; absent when the server hands none out |

| Feature | Means |
|---|---|
| `app_field_many` | a parameter of an app's action may take several of its choices, `type = "many"` ([the manifest](app-manifest.md#actions), [ADR 65](../adr/0065-what-an-apps-screen-may-hold.md#forms)) |
| `app_field_when` | a field of an app's form may be shown only while another has one of some values, `when` ([the manifest](app-manifest.md#actions), [ADR 65](../adr/0065-what-an-apps-screen-may-hold.md#forms)) |
| `app_fields` | the fields of an app's form that take a day, an exact number, an amount, a photograph or a file, and an app's pictures ([ADR 87](../adr/0087-the-screen-language-of-an-app.md)) |
| `app_marks` | a row of an app has an icon, a mark and a value; an app sends a board of `days` and a chart with an `axis`, and may tell one user something ([ADR 87](../adr/0087-the-screen-language-of-an-app.md), part 3) |
| `apps` | installed apps, `/api/v1/apps/...` |
| `comms` | the communications layer, `/api/v1/comms/...` |
| `docs` | the reference at `/api/v1/docs` and as MCP resources |
| `events` | the event log, the stream and notifications |
| `mcp` | MCP at `/mcp` |
| `password` | signing in with a name and a password, `/api/v1/session/password`; only while some user has one |
| `pool` | the machine pool and the agent protocol |
| `schema` | the JSON Schema at `/api/v1/schema` |
| `second_factor` | a user may have a second factor: `/api/v1/session/password` may ask for a code, and `/api/v1/session/code` takes it ([ADR 90](../adr/0090-a-second-factor.md)) |
| `sections` | sections as data, `/api/v1/sections` |

The Rust client checks with `Client::compatibility()`: it returns
`ClientError::Incompatible` when `api` is not `1` or the client is older
than `min_client`, and `Client::require(feature)` returns the same error
when a feature is missing. An older server that answers no `api` field is
taken as `api: 1` with no features.

## The schema

`GET /api/v1/schema` answers a JSON Schema (draft 2020-12) whose `$defs`
hold the public JSON types, derived from the core's Rust types:

| Definition | What it is |
|---|---|
| `Screen` | a screen of blocks, as `/api/v1/ui/{module}` serves it |
| `Event`, `EventPage`, `Notification` | the event log and the notification centre |
| `SectionDeclaration` | a section, as `/api/v1/sections` lists it |
| `ErrorEnvelope` | the body of a refusal: `error`, and `kind`, `message`, `field` when the route has them |

The snapshot `schema/api-v1.schema.json` is the schema of the last change
that touched it. The test `schema_snapshot` fails when the derived schema
removes a definition, a property or a variant of the snapshot, changes a
type, or changes which properties are required. An additive change passes;
refresh the snapshot in the same change with
`PAAPEOS_UPDATE_SCHEMA=1 cargo test -p paapeos-core --test schema_snapshot`.

## The reference, from the server

The pages of `docs/reference/` are compiled into the binaries:

| Where | How |
|---|---|
| HTTP | `GET /api/v1/docs` lists them; `GET /api/v1/docs/{slug}` answers one as Markdown |
| MCP | `resources/list` and `resources/read`, URIs `paapeos://docs/{slug}` |
| Command line | `paapeos docs` lists them, `paapeos docs <slug>` prints one; no server needed |

The slug is the file name without `.md`, such as `compatibility` or
`app-manifest`.

## Extending paapeOS

An extension is a separate process that speaks the app protocol over
HTTP; nothing is loaded into the server. See
[Write an app from zero](../how-to/write-an-app-from-zero.md).
