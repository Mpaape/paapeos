# 14. The app protocol over HTTP, and its threat model

Date: 2026-12-15. Status: proposed.

## Context

An app that is not compiled into paapeOS runs as its own program, often on
another machine of the homelab, written by someone else. paapeOS must show
its screens, run its actions, read its events and answer its searches,
without trusting it, and without giving it a way into the core or into the
other apps.

## Decision

The protocol is `paapeos-app/1`. **The core asks; the app answers.** An app
never calls the core except to read back what it was granted.

| Route of the app | Used for |
|---|---|
| `GET /.well-known/paapeos/manifest` | its manifest as JSON, read at install and update, without the secret |
| `GET <health.path>` | its health, by status only |
| `GET /paapeos/v1/screens/{screen}` | a widget, as the core's screen blocks |
| `POST /paapeos/v1/actions/{id}` | an action the core already checked and audited |
| `GET /paapeos/v1/events?after=` | its events since a cursor |
| `GET /paapeos/v1/search?q=&limit=` | search results |

Every call carries `Authorization: Bearer <secret>` (the secret the core
made at install, shown once to the operator), `Accept-Language`,
`X-Paapeos-Version` and `X-Paapeos-Request`; a call for a person also
`X-Paapeos-Actor` and `X-Paapeos-Role`, for the app's own records only.
The app reads back a capability with the same secret at
`GET /api/v1/apps/self/capabilities/{capability}`, only when granted.

### Threat model

| Threat | Defence |
|---|---|
| An operator, or a manifest, points the server at an arbitrary host (SSRF) | The server contacts an app only at a host in `[app_platform] allowed_hosts`, checked at install **and on every call**; nothing is contacted while the list is empty or the platform is off. |
| A redirect sends the secret elsewhere | Redirects are followed only on the same scheme, host and port, at most three; any other is an error. No cookies are kept. |
| A slow or endless answer ties the server up | A time limit per call and per connection; answers are read in pieces and dropped past 256 KiB whatever `Content-Length` says; only `application/json`. At most 64 event streams; the bus is bounded (ADR 15). |
| An app injects markup or script into a front end | An app sends blocks, never HTML. The core parses each block on its own, keeps only the types the widget declares, drops forms, logs, commands, internal targets and module links, keeps an address only when `http` or `https`, removes control characters and cuts every list and text. A front end escapes what it draws, as for every screen. |
| An app runs a core action, or another app's | No command of any kind survives sanitising. An app's own actions run only through `POST /api/v1/apps/installed/{id}/actions/{action}` or the catalog, by whom the use case admits (an operator, or the household for an action made for it: [ADR 22](0022-credentials-and-audience.md)), when granted, with parameters checked against their declaration, audited `requested` before the app is called and then with the outcome. |
| An app acts as a person | The app never receives a person's token or session; it gets a name and a role for its records. |
| An app reads more than it was granted | Its secret reaches only the `app` route, and the use case checks the grant on every read; a disabled app reads nothing. A person's token reaches no app route. |
| An app floods events or notifications | At most 100 events a call, once a minute; undeclared ids are dropped; an event notifies only when the app is enabled, granted `notify`, and declares it `opt_in`, and only people who subscribed. |
| A hostile manifest | Bounded and closed (ADR 13), parsed as data. |
| The secret leaks from the store | It is kept in the state file, which holds the audit log too: protect it as the configuration. Removing an app forgets it; re-installing makes a new one. |

| A name in the allowed list is pointed elsewhere by its DNS (rebinding) | The adapter resolves names itself and refuses loopback, unspecified, link-local (cloud metadata), multicast and broadcast addresses; an address written as an IP is not resolved, so an owner may allow one on purpose. |

What it does **not** defend against: an app that lies in its own data (the
screens say what the app says), a compromised host in the allowed list, and
a name whose DNS is turned to another private host of the network: list
names only from a zone you trust, or list addresses.

### The port and the transport

The core names no transport (AGENTS.md, premise 2). Its port, `AppClient`,
speaks the protocol's terms: an `AppRequest` (the manifest, a screen, an
action with its body, events after a cursor, a search) and an `AppCall`
(the endpoint, the secret, the language, the person, the request's id), and
`is_up(address, health check)`. The HTTP routes above, the headers, the
status codes and `expect_status` are the adapter's
(`paapeos_providers::app_protocol::HttpAppClient`). Another transport (a
local socket, an in-process app) implements the same port without faking
HTTP.

## Consequences

- Installing an app opens no port and creates no route outside
  `/api/v1/apps/...` on the core.
- The app keeps its event cursor; a core restart may ask again from the
  last cursor it kept, so an app should honour `after`.
- Action buttons inside an app's screens are not in version 1: actions run
  from the API, the command line and, later, the shell, which draws them
  from the manifest.

## Alternatives

- **Apps push to the core.** Rejected for events and screens: an inbound
  credential per app, and a core that must accept traffic from apps. Pull
  keeps one direction.
- **Following any redirect, like a browser.** Rejected: the secret would
  follow it.
- **Allowing any private address.** Rejected: an allow-list is explicit and
  can be narrowed without touching installed apps.
