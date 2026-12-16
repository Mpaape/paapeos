# HTTP API reference

Every route the server answers, from the route catalog
(`paapeos_web::routes::catalog`) and kept in step with it by a test
(`crates/paapeos-web/tests/api_reference.rs`): a route that is added or
removed, or whose kind or access rule changes, fails the build until this
page says so. The same table, as JSON, is served at `GET /api/v1/routes`.

paapeOS answers four kinds of client from one process:

| Client | Entry | Format |
|---|---|---|
| People | pages such as `/` and `/infra` | HTML; no script but the service worker |
| Native clients and scripts | `/api/v1/*` | JSON |
| Other front ends (phone, TV, desktop, the terminal) | `/api/v1/ui/{module}` | JSON: the screen as generic blocks, translated |
| AI agents | `/api/v1/context` and `/mcp` | Markdown, Model Context Protocol ([MCP reference](mcp.md)) |

Reading is open by default; `[auth] mode = "token"` puts every route that is
not `public` behind a token. One route changes something: the restart action.

## Routes

**Kind** says what the route is for. **Access** says who may call it:

| Access | Open mode | Token mode |
|---|---|---|
| `public` | anyone | anyone |
| `read` | anyone | a token or a session |
| `act` | a token or a session | a token or a session |

Whether the caller may carry out an action (the `operator` role) is decided
by the action itself, which records the refusal.

### Pages (HTML for people)

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/` | page | read | Overview: overall health and what needs attention |
| `GET` | `/apps` | page | read | Every web app, with whether it answers |
| `GET` | `/media` | page | read | Media libraries and what is playing |
| `GET` | `/code` | page | read | Repositories on the code host |
| `GET` | `/agents` | page | read | AI agents and the workloads that run them |
| `GET` | `/infra` | page | read | Machines, cluster nodes and workloads |
| `GET` | `/storage` | page | read | Filesystems and replicated volumes |
| `GET` | `/network` | page | read | Every name, as each DNS server resolves it |
| `GET` | `/monitoring` | page | read | Firing alerts and health checks |
| `GET` | `/ml` | page | read | Models served and published |
| `GET` | `/vault` | page | read | Whether the password vault answers |
| `GET` | `/services` | page | read | The service map: every registered service, what it feeds and whether it answers |
| `GET` | `/lang/{code}` | page | public | Choose the interface language (en, es, pt) and go back |
| `GET` | `/theme/{mode}` | page | public | Choose the theme (auto, light, dark) and go back |
| `GET` | `/refresh/{state}` | page | public | Turn the automatic refresh of pages on or off for this browser, and go back |
| `GET` | `/login` | page | public | Sign in: exchange an API token for a browser session |
| `POST` | `/login` | page | public | Sign in form (token, next, remember): sets an HttpOnly session cookie |
| `POST` | `/logout` | page | act | Sign out form (csrf): closes the session |
| `GET` | `/sessions` | page | act | Devices: the signed-in sessions the caller may see, to sign out or revoke |
| `POST` | `/sessions/revoke` | page | act | Revoke button of the Devices page (id, csrf); audited |
| `GET` | `/login/device` | page | public | Sign in from another device: the code and QR code to approve, looked at again until approved |
| `POST` | `/login/device` | page | public | Ask for a code to be approved from a signed-in device; same site only |
| `GET` | `/device` | page | act | Approve a device (code): shows what asks to sign in; changes nothing |
| `POST` | `/device` | page | act | Approve or deny a device (code, role, decision, csrf; token to grant operator, remember for a browser); audited |
| `POST` | `/actions/restart` | page | act | Restart button of the Infra page (namespace, kind, name, csrf); audited |

### JSON API (clients, scripts and agents)

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/api/v1/context` | api | read | Markdown for agents: the owner's notes, then the live state of every module |
| `GET` | `/context.md` | api | read | Same document as /api/v1/context |
| `GET` | `/api/v1/routes` | api | read | This catalog |
| `GET` | `/api/v1/version` | api | public | Server name and version |
| `GET` | `/api/v1/whoami` | api | read | Who the caller is: the access mode, and the token's name and role |
| `POST` | `/api/v1/device/code` | api | public | Ask to sign in from another device (RFC 8628, form: device_name): device code, user code, approval link, QR code |
| `POST` | `/api/v1/device/token` | api | public | Collect an approved device's credential (RFC 8628, form: grant_type, device_code); errors as RFC 6749 |
| `GET` | `/api/v1/sessions` | api | act | Signed-in sessions: all for an operator, the caller's token's otherwise; never a secret |
| `DELETE` | `/api/v1/sessions/{id}` | api | act | Revoke one session the caller may see; audited |
| `GET` | `/api/v1/audit` | api | read | The audit log, newest first (?limit=, at most 1000): who did what, when, and how it ended |
| `GET` | `/api/v1/history/{service}` | api | read | One service's health samples, newest first (?limit=, at most 10000) |
| `POST` | `/api/v1/actions/restart` | api | act | Rolling restart of a workload ({namespace, kind, name}); operator only, audited |
| `GET` | `/api/v1/overview` | api | read | Overall health and the list of what needs attention |
| `GET` | `/api/v1/apps` | api | read | Apps with URL, source and health |
| `GET` | `/api/v1/media` | api | read | Media servers: libraries and current playback |
| `GET` | `/api/v1/code` | api | read | Code hosts and their repositories |
| `GET` | `/api/v1/agents` | api | read | Agents with workload and health |
| `GET` | `/api/v1/infra` | api | read | Machines, cluster nodes, workloads |
| `GET` | `/api/v1/storage` | api | read | Filesystems and replicated volumes |
| `GET` | `/api/v1/network` | api | read | DNS servers and how each resolves every name |
| `GET` | `/api/v1/monitoring` | api | read | Firing alerts and health checks |
| `GET` | `/api/v1/ml` | api | read | Model sources and their models |
| `GET` | `/api/v1/vault` | api | read | Vault status; never secrets |
| `GET` | `/api/v1/services` | api | read | Registered services: adapter, capabilities, modules fed, where each runs, health |
| `GET` | `/api/v1/inventory` | api | read | Machines and devices as the owner declared them: address, role, hardware, how to reach each |
| `GET` | `/api/v1/adapters` | api | read | Kinds of service this build can talk to, with the options each accepts |
| `GET` | `/api/v1/ui/{module}` | api | read | One module's screen as generic blocks, translated (Accept-Language): for any front end |

### MCP (AI agents)

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `POST` | `/mcp` | mcp | read | Model Context Protocol over HTTP: one JSON-RPC message per request |

### System (the server itself)

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/healthz` | system | public | Liveness probe |
| `GET` | `/assets/{file}` | system | public | Files of the web interface: app.css, pwa.js, icon.svg and the app icons |
| `GET` | `/manifest.webmanifest` | system | public | Web app manifest, to install the interface as an app |
| `GET` | `/sw.js` | system | public | Service worker: keeps the offline page and the interface's files, never data |
| `GET` | `/offline` | system | public | What the installed app shows when the server cannot be reached |

Module routes (`/api/v1/<module>`) answer the module's aggregate as
`paapeos-app` serializes it (`Overview`, `Infra`, `Storage`...); every piece
of data in it is a [section](#sections). `/api/v1/ui/{module}` takes the
module's slug: `overview`, `apps`, `media`, `code`, `agents`, `infra`,
`storage`, `network`, `monitoring`, `ml`, `vault` or `services`.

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

Each route has an access rule, listed as **Access** in the [route table](#routes).

| Status | Meaning |
|---|---|
| 401 | no token or session where one is needed, or a bearer token that is not valid (`WWW-Authenticate: Bearer`) |
| 403 | the action was refused (body: the audit event), or a browser form without its CSRF token |

People sign in on `/login`, which exchanges a token for a session cookie (`HttpOnly`, `Secure`, `SameSite=Strict`), or on `/login/device` by approving the browser from a device that is already signed in. A page asked for without a session in token mode redirects to `/login`.

A session ends after `[auth] session_hours`, and its cookie has no `Max-Age`, so it also goes when the browser closes. With "Remember this device" ticked it renews itself as it is used, ends after `remember_idle_days` without use and after `remember_max_days` in any case, survives a restart when `[state] path` is set, and its cookie lasts as long. Signing in again in a browser that has a session ends that session. One token keeps at most 32 sessions: beyond it, its own least recently used one ends (audited as `session.evict`). With 1024 sessions open, a new sign-in is refused (`429`). Its secret is replaced as it is used: the answer that carries a new one also carries `Cache-Control: no-store`. See [stay signed in on your devices](../how-to/stay-signed-in.md) and [ADR 9](../adr/0009-remembered-devices.md).

A program that signed in from another device (`paapeos login`) sends its own credential, `paapeos_device_<id>_<secret>`, as a bearer token, exactly like an API token. It acts with the role it was granted and ends when it is revoked, when it goes unused for `remember_idle_days`, after `remember_max_days`, when the token of the person who approved it leaves the configuration or changes role, or when the session that approved it is found copied or is revoked.


How to switch it on, step by step: [Turn on token sign-in](../how-to/enable-token-login.md).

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
| 429 | too many actions from this caller: more than 10 attempts (refusals included) in a minute. Nothing was tried; `Retry-After` says when to try again. Only the first attempt over the limit is recorded |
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


How to allow it: [Allow the restart action](../how-to/allow-restart.md).

## Sessions and devices

### `GET /api/v1/sessions`

The sessions the caller may see: every one for an operator; for a viewer, those opened with the caller's own token that act with no more than viewer (a device approved as viewer does not see the operator sessions of the token that approved it). Never a secret nor a digest. `persistent` says whether sessions survive a restart (`[state] path` is set).

```json
{ "persistent": true,
  "sessions": { "state": "ready", "data": [
    { "id": "4f1c…", "name": "phone", "role": "operator", "kind": "browser",
      "device": "Firefox · Android", "approved_from": null, "remember": true,
      "created_at": "2026-12-14T18:00:00Z", "last_used_at": "2026-12-15T08:10:00Z",
      "expires_at": "2027-01-14T08:10:00Z", "current": false } ] } }
```

`kind` is `browser` or `device` (a program's credential); `approved_from` names the device that approved it, when another device did. `expires_at` is when it ends unless it is used again.

### `DELETE /api/v1/sessions/{id}`

Revokes one session the caller may see, and the sessions it approved: that device is signed out at its next request, the others stay signed in. The request is audited (`session.revoke`, `requested` then the result) and the answer is the last event. 404 for a session that does not exist or that the caller may not see; 503 when the audit log cannot be written (nothing was done). A browser session sends its CSRF token in `X-CSRF-Token`.

### `POST /api/v1/device/code`

A device asks to sign in without a token ([RFC 8628](https://www.rfc-editor.org/rfc/rfc8628) §3.1). Form fields: `device_name`, the program's own short name for the device (optional; at most 40 plain characters are kept), and `client_id`, accepted and ignored.

```sh
curl -s -X POST -d device_name=laptop https://paapeos.homelab.example/api/v1/device/code
```

```json
{ "device_code": "9b2e….c41f…", "user_code": "BCDF-GHJK",
  "verification_uri": "https://paapeos.homelab.example/device",
  "verification_uri_complete": "https://paapeos.homelab.example/device?code=BCDF-GHJK",
  "expires_in": 600, "interval": 5, "qr_svg": "<svg …>" }
```

`device_code` is a secret for the asking device only; a person approves `user_code` (eight consonants, no vowel or digit to mistake) on `/device`, typed or through `verification_uri_complete` and its QR code. The links start with `[server] public_url` when it is set, else with the request's `Host`. A code lasts 10 minutes and works once; at most 16 wait at once, at most 3 from one address, and each address may ask 5 times a minute (`429 too_many_requests`, with `Retry-After` for the rate). The address is the peer's: `X-Forwarded-For` counts only from a peer listed in `[server] trusted_proxies`.

### `POST /api/v1/device/token`

The device polls, no faster than `interval`, with `grant_type=urn:ietf:params:oauth:grant-type:device_code` and its `device_code` in the form body. Once approved it gets, once, a credential of its own (when its session cannot be opened yet, the approval is kept and the answer is `slow_down`):

```json
{ "access_token": "paapeos_device_….", "token_type": "Bearer", "expires_in": 2592000,
  "session": "4f1c…", "name": "phone", "role": "viewer" }
```

Until then the answer is `400` with `{"error": …, "error_description": …}` as RFC 6749 §5.2 writes it:

| `error` | Meaning |
|---|---|
| `authorization_pending` | nobody decided yet: ask again after `interval` |
| `slow_down` | polled too soon: wait 5 seconds more from now on |
| `access_denied` | a person denied it |
| `expired_token` | it expired before it was approved |
| `invalid_grant` | not a device code this server handed out, or already collected |
| `unsupported_grant_type`, `invalid_request` | the form is wrong |

On `/device`, granting `operator` needs the approver's token typed again in the `token` field (a copy of the browser's cookie alone grants `viewer` at most), and a browser is remembered only when the approver ticks `remember`.

`temporarily_unavailable` (503) means the server has no session store or cannot write its audit log. Requests, approvals, denials and expiries are audited (`device.request`, `device.approve`, `device.deny`, `device.expire`).

## Sections

Every piece of data in a JSON answer is a section in one of three states:

```json
{ "state": "ready", "data": [] }
{ "state": "not_configured" }
{ "state": "failed", "data": "prometheus: connection failed", "kind": "unreachable" }
```

`data` of a failed section is a sentence for people. `kind` says what kind
of failure it is, so a client can react without parsing the sentence:
`timeout`, `unauthorized` (check the service's token), `not_found`,
`unreachable`, `invalid` (an answer paapeOS cannot read, or a configuration
that cannot work), `unsupported` or `other`. `timeout` and `unreachable` may
pass if asked again later. A client should read a kind it does not know,
and a failed section without `kind` (servers before 0.9), as `other`.

An empty list inside `ready` means the provider answered and has nothing. It is never used to hide a failure.


## Errors

An unknown address answers 404: a page with the navigation, or
`{"error": "not_found"}` under `/api/` and for clients that ask for JSON.
Every answer, errors included, carries the content security policy,
`X-Content-Type-Options: nosniff`, `Cache-Control: no-store` (files of the
interface excepted) and `Referrer-Policy: same-origin`.

## Screens for other front ends

`GET /api/v1/ui/{module}` returns a module's screen as the kernel built it:
`{ module, title, blocks }`, in the language of `Accept-Language` (`en`,
`es`, `pt`). The built-in pages are drawn from exactly this. The block
contract is explained in [UI in blocks](../explanation/ui-blocks.md).

## Context for agents

`GET /api/v1/context` (also `/context.md`) returns one Markdown document: the
owner's notes file (`[context] notes_file`), then the live state of every
module, the inventory and the routes. An agent that reads it knows the rules
of the house and what is true right now. The same document is the MCP tool
`lab_context`.

## The route catalog

Every route is declared once, in `crates/paapeos-web/src/routes.rs`: method,
path, kind, access and a one-line summary, next to the controller that serves
it. Four things are built from or checked against that table, so they cannot
drift apart:

- the HTTP router;
- `GET /api/v1/routes`, which returns the table as JSON;
- the "Routes" section of the context for agents;
- this page, by the test named above.

A test also requests every `GET` route in the catalog and fails if one is not
served, and another checks that the `paapeos` command reaches every route
([parity](cli-tui-parity.md)).

```sh
curl -s -H "Authorization: Bearer $PAAPEOS_TOKEN" https://paapeos.homelab.example/api/v1/routes
```

```json
[{ "method": "GET", "path": "/api/v1/overview", "kind": "api", "access": "read",
   "summary": "Overall health and the list of what needs attention" }]
```

## Adding a route

1. Write the controller function in `controllers/` (pages, api, mcp or system). It asks a use case and shapes the answer; it holds no logic.
2. Add one line to the catalog in `routes.rs`, with `.with(Access::...)` when it is not the default (`read`, or `public` for system routes). An action goes through a use case that audits it; a controller never calls a write port.
3. Add its row to the route table on this page; the test fails until you do.
4. For a new MCP read tool, add it to `TOOLS` in `mcp.rs`, to the `match` in `call_tool` and to the [MCP reference](mcp.md). A test calls every read tool and checks that the MCP reference lists it.

