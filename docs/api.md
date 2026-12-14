# API, route catalog and MCP

paapeOS answers three kinds of client from one process:

| Client | Entry | Format |
|---|---|---|
| People | pages such as `/` and `/infra` | HTML, no script |
| Native clients and scripts | `/api/v1/*` | JSON |
| Other front ends (phone, TV, desktop) | `/api/v1/ui/{module}` | JSON: the screen as generic blocks, translated |
| AI agents | `/api/v1/context` and `/mcp` | Markdown, Model Context Protocol |

Everything is read-only in this version, and there is no sign-in yet: keep paapeOS on a network you trust.

## The route catalog

Every route is declared once, in `crates/paapeos-web/src/routes.rs`: method, path, kind and a one-line summary, next to the controller that serves it. Three things are built from that table, so they cannot drift apart:

- the HTTP router;
- `GET /api/v1/routes`, which returns the table as JSON;
- the "Routes" section of the context for agents.

A test requests every `GET` route in the catalog and fails if one is not served.

```sh
curl -s https://paapeos.example.internal/api/v1/routes
```

```json
[{ "method": "GET", "path": "/api/v1/overview", "kind": "api",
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

Tools, all read-only and without arguments:

| Tool | Returns |
|---|---|
| `lab_context` | the context document; call it first |
| `overview`, `apps`, `agents`, `infra`, `storage`, `network`, `monitoring`, `media`, `code`, `machine_learning`, `vault` | one module, the same JSON as `/api/v1/<module>` |
| `services`, `adapters` | the service map and the kinds of service that can be registered |
| `routes` | the route catalog |

Connect a client by giving it the URL. For example:

```sh
claude mcp add --transport http paapeos https://paapeos.example.internal/mcp
```

A request that carries an `Origin` header from another site is refused, so a web page cannot drive the endpoint through a browser.

## Adding a route

1. Write the controller function in `controllers/` (pages, api, mcp or system). It asks a use case and shapes the answer; it holds no logic.
2. Add one line to the catalog in `routes.rs`.
3. For a new MCP tool, add it to `TOOLS` in `mcp.rs` and to the `match` in `call_tool`. A test calls every tool.
