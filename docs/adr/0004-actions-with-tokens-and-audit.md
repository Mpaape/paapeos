# 4. Actions behind tokens, roles and an audit log

Date: 2026-12-14. Status: accepted, amended by [ADR 17](0017-single-sign-on.md) (single sign-on), [ADR 86](0086-signing-in-without-a-token.md) (the first administrator needs no token) and [ADR 12](0012-remembered-devices.md) (sessions kept in the state store, remembered devices, signing in from another device). Supersedes [ADR 1](0001-read-only-first.md).

## Context

ADR 1 kept paapeOS read-only until it had sign-in, and promised that actions would come with sign-in and an audit record. The owner now wants to operate the lab from clients (a command line, a terminal interface, a phone), and a review found that the read-only API itself is a risk: the context for agents, the inventory and the MCP tools answer anyone who reaches the server.

paapeOS runs on a home network, often without an identity provider, and must stay one binary with no external database.

## Decision

- **Identity is an API token.** The owner creates tokens with `paaped token new`; the configuration holds only their SHA-256 hash (or the path of a file holding the token, for a Kubernetes Secret), with a name and a role. Tokens carry 256 random bits, so a fast hash is enough; they are compared in constant time. Browsers exchange a token for a session cookie (`HttpOnly`, `Secure`, `SameSite=Strict`) on `/login`; forms that change something carry a per-session CSRF token. OpenID Connect may come later behind the same roles.
- **Two roles.** `viewer` reads; `operator` reads and acts.
- **Two modes.** `[auth] mode = "open"` keeps the earlier behaviour for reading, with a warning in the log and on every page. `mode = "token"` makes every route but `/healthz`, the stylesheet and `/login` require a token or a session. In both modes an action needs a signed-in caller, and the use case checks the operator role.
- **Actions are use cases, and every one is audited.** The use case checks the role, the target and the owner's allow-list, records a refusal as one event, and records an attempt as a `requested` event *before* anything changes, then its result. If the request cannot be recorded, nothing is done. The audit log lives in paapeOS's own embedded database (redb), with the health history of every service.
- **Off by default.** The first action, a rolling restart of a Deployment, StatefulSet or DaemonSet, only works in namespaces listed in `[actions] restart_namespaces`, which is empty by default. The read-only Kubernetes role shipped in `deploy/` grants no `patch`; the owner adds it per namespace.
- The MCP restart tool is annotated as destructive and only accepts a bearer token, never a browser session.

## Consequences

- An installation that changes nothing keeps working exactly as before, reads included, and gains a warning.
- Losing a token means removing its entry from the configuration and restarting; sessions live in memory and end on restart.
- Without `[state] path` the audit log is kept in memory, bounded, and lost on restart; paaped warns about it.
- The `Secure` cookie needs HTTPS (or `localhost`): browsers drop it on plain HTTP, so signing in with a browser requires TLS in front of paapeOS. Token clients are not affected.
