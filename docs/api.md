# API, route catalog and MCP

paapeOS answers three kinds of client from one process:

| Client | Entry | Format |
|---|---|---|
| People | pages such as `/` and `/infra` | HTML; no script but the service worker |
| Native clients and scripts | `/api/v1/*` | JSON |
| Other front ends (phone, TV, desktop) | `/api/v1/ui/{module}` | JSON: the screen as generic blocks, translated |
| AI agents | `/api/v1/context` and `/mcp` | Markdown, Model Context Protocol |

Reading is open by default; `[auth] mode = "token"` puts every route behind a token. One route changes something: the restart action. See [Authentication](#authentication) and [Actions](#actions).

## Authentication

Clients send an API token:

```sh
curl -s -H "Authorization: Bearer $PAAPEOS_TOKEN" https://paapeos.homelab.example/api/v1/whoami
```

```json
{ "mode": "token", "signed_in": true, "name": "phone", "role": "operator", "via": "token" }
```

The owner creates a token and gets the entry for the configuration file with:

```sh
paaped token new --name phone --role operator
echo "$TOKEN" | paaped token hash     # the hash of an existing token
```

Each route has an access rule, listed as `access` in the route catalog:

| `access` | Open mode | Token mode |
|---|---|---|
| `public` | anyone | anyone |
| `read` | anyone | a token or a session |
| `act` | a token or a session | a token or a session |

Whether the caller may carry out the action (the `operator` role) is decided by the action itself, which records the refusal.

| Status | Meaning |
|---|---|
| 401 | no token or session where one is needed, or a bearer token that is not valid (`WWW-Authenticate: Bearer`) |
| 403 | the action was refused (body: the audit event), or a browser form without its CSRF token |

People sign in on `/login`, which exchanges a token for a session cookie (`HttpOnly`, `Secure`, `SameSite=Strict`). A page asked for without a session in token mode redirects there.

## Actions

### `POST /api/v1/actions/restart`

Rolling restart of a workload, the way `kubectl rollout restart` does it.

```sh
curl -s -X POST -H "Authorization: Bearer $PAAPEOS_TOKEN" -H 'content-type: application/json' \
  -d '{"namespace":"apps","kind":"Deployment","name":"wiki"}' \
  https://paapeos.homelab.example/api/v1/actions/restart
```

`kind` is `Deployment`, `StatefulSet` or `DaemonSet`. The answer is the audit event:

```json
{ "at": "2026-12-14T18:00:00Z", "actor": "phone", "action": "workload.restart",
  "target": "Deployment apps/wiki", "outcome": { "result": "succeeded" } }
```

| Status | Outcome |
|---|---|
| 200 | `succeeded`: the cluster accepted the restart |
| 400 | the body is not `{namespace, kind, name}` or the kind is unknown (not audited) |
| 403 | `refused`: not an operator, a namespace not in `[actions] restart_namespaces`, an invalid name, or nothing configured that can restart (`detail` says which) |
| 502 | `failed`: the cluster refused or did not answer (`detail` has its error) |
| 503 | the audit log cannot be written; when the request itself could not be recorded nothing was done |

A browser session may call it only with its CSRF token in `X-CSRF-Token`. The Infra page offers the same action as a button, to operators only, on workloads of the allowed namespaces.

### `GET /api/v1/audit?limit=100`

The audit log, newest first, as a section of events (at most 1000). Each attempt appears twice: `requested`, written before anything changes, then its result. Refusals appear once.

### `GET /api/v1/history/{service}?limit=1440`

One service's health samples, newest first (at most 10000), by service `id`; 404 for an unknown id. One sample of every service is taken every `[state] sample_seconds` and kept for `history_days`.

```json
{ "state": "ready", "data": [{ "at": "2026-12-14T18:00:00Z", "health": "up" }] }
```

### `GET /api/v1/whoami`

The access mode and who the caller is (`name` and `role` are `null` for an anonymous caller in open mode).

## The route catalog

Every route is declared once, in `crates/paapeos-web/src/routes.rs`: method, path, kind and a one-line summary, next to the controller that serves it. Three things are built from that table, so they cannot drift apart:

- the HTTP router;
- `GET /api/v1/routes`, which returns the table as JSON;
- the "Routes" section of the context for agents.

A test requests every `GET` route in the catalog and fails if one is not served.

```sh
curl -s -H "Authorization: Bearer $PAAPEOS_TOKEN" https://paapeos.homelab.example/api/v1/routes
```

```json
[{ "method": "GET", "path": "/api/v1/overview", "kind": "api", "access": "read",
   "summary": "Overall health and the list of what needs attention" }]
```

## Sections

Every piece of data in a JSON answer is a section in one of three states:

```json
{ "state": "ready", "data": [] }
{ "state": "not_configured" }
{ "state": "failed", "data": "prometheus: connection failed" }
```

An empty list inside `ready` means the provider answered and has nothing. It is never used to hide a failure.

## Screens for other front ends

`GET /api/v1/ui/{module}` returns a module's screen as the kernel built it: `{ module, title, blocks }`, in the language of `Accept-Language`. The built-in pages are drawn from exactly this. The contract is described in [services.md](services.md).

## Context for agents

`GET /api/v1/context` (also `/context.md`) returns one Markdown document: the owner's notes file (`[context] notes_file`), then the live state of every module, then the routes. An agent that reads it knows the rules of the house and what is true right now.

## MCP

`POST /mcp` speaks the Model Context Protocol over HTTP: one JSON-RPC message per request, one JSON answer. It offers no event stream, so `GET /mcp` answers 405, and it keeps no session.

Read tools, without arguments:

| Tool | Returns |
|---|---|
| `lab_context` | the context document; call it first |
| `overview`, `apps`, `agents`, `infra`, `storage`, `network`, `monitoring`, `media`, `code`, `machine_learning`, `vault` | one module, the same JSON as `/api/v1/<module>` |
| `services`, `adapters` | the service map and the kinds of service that can be registered |
| `routes` | the route catalog |

One action tool:

| Tool | Does |
|---|---|
| `restart_workload` | `{namespace, kind, name}`: the restart action above. Annotated `destructiveHint: true`. Needs a bearer token of an operator (a browser session is not accepted); the result is the audit event, with `isError` unless it succeeded. |

Connect a client by giving it the URL, and a token in token mode. For example:

```sh
claude mcp add --transport http paapeos https://paapeos.homelab.example/mcp \
  --header "Authorization: Bearer $PAAPEOS_TOKEN"
```

A request that carries an `Origin` header from another site is refused, so a web page cannot drive the endpoint through a browser.

## Adding a route

1. Write the controller function in `controllers/` (pages, api, mcp or system). It asks a use case and shapes the answer; it holds no logic.
2. Add one line to the catalog in `routes.rs`, with `.with(Access::...)` when it is not the default (`read`, or `public` for system routes). An action goes through a use case that audits it; a controller never calls a write port.
3. For a new MCP read tool, add it to `TOOLS` in `mcp.rs` and to the `match` in `call_tool`. A test calls every read tool.
