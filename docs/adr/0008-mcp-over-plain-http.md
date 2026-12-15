# 8. MCP over plain HTTP, without sessions or streams

Date: 2026-12-14. Status: accepted.

## Context

AI agents should be able to read the homelab and, when the owner allows,
act on it. The Model Context Protocol is what agent clients speak. Its HTTP
transport allows a session id and a server-sent event stream; paapeOS is one
small server that answers each request from its use cases and keeps no
per-client state.

## Decision

- `POST /mcp` takes one JSON-RPC message and returns one JSON answer. There
  is no event stream (`GET /mcp` answers 405) and no session.
- Every read tool is one use case with no arguments and returns the same JSON
  as the matching API route; `lab_context` returns the context document and
  the server's instructions tell the model to call it first.
- The one action tool, `restart_workload`, is annotated destructive, accepts
  only a bearer token of an operator (never a browser session) and goes
  through the same audited use case as the API.
- A request with an `Origin` header from another site is refused, so a web
  page cannot drive the endpoint through the owner's browser.
- The endpoint follows the route's access rule like any other route.

## Consequences

- Any client that can send an HTTP request can use it; nothing is kept
  between calls, so restarts and several replicas of a client need nothing.
- No server-initiated notifications: an agent asks again to see changes.
- Tools and their documentation stay in step through tests
  ([MCP reference](../reference/mcp.md)).
