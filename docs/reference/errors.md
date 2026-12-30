# Error reference

The action catalog's routes (`GET /api/v1/actions`, `POST /api/v1/actions/{id}`,
`GET /api/v1/operations/{id}`), the MCP action tools and `paapeos call` answer
every refusal with one envelope ([ADR 23](../adr/0023-action-catalog.md)):

```json
{
  "kind": "too_many",
  "message": "too many actions in a short time: try again in 42 s",
  "hint": "wait retry_after seconds, then ask again",
  "retry_after": 42,
  "needs": null,
  "docs": "docs/reference/errors.md#too_many",
  "error": "too many actions in a short time: try again in 42 s"
}
```

| Field | Always | What |
|---|---|---|
| `kind` | yes | A word from the list below. A client acts on it, never on `message`. |
| `message` | yes | What happened, for people. It may quote a service or an app: untrusted text. |
| `hint` | yes | What to do about it. |
| `retry_after` | no | Seconds to wait before asking again (also the `Retry-After` header). |
| `needs` | no | What is missing: a parameter, a setting such as `[pool] enabled`, a role. |
| `docs` | no | Where to read more. |
| `error` | yes | `message` again, for clients that read only `error`, as every refusal of the API has carried since 0.9. |

Over MCP the envelope is the `structuredContent` of an answer with
`isError: true`, under the `untrusted` note. `paapeos call` prints
`kind: message` and the hint, or the envelope itself with `--json`, and
exits with a code other than 0.

A kind this build does not know, from a newer server, reads as `unknown`;
show `message`.

## Kinds

A test fails when a kind the server sends has no heading here, or when a
refusal of the pool, the apps or the communications layer maps to a kind
that is not one of these.

### `unauthorized`

HTTP 401. Not signed in: send an API token as `Authorization: Bearer`.

### `forbidden`

HTTP 403. Signed in, but not allowed: the action needs a higher role
(`needs` says which) or, for whom has not got it, a rule of
[`[access]`](configuration.md#access) that grants `operate` on what it is
about; such a rule shows the thing and does not grant its actions
(`needs` is `[access]`); a program ran an app's action made for the
people of the house, without the grant of one of them to open their apps; a browser session did not send its CSRF token in
`X-CSRF-Token` from the same origin, or a policy refused it (the pool's
profile, an app's host). A device that another device let in less than 24
hours ago is told until when it waits to give or take an administrator's or a
viewer's access ([ADR 86](../adr/0086-signing-in-without-a-token.md)). The
attempt is audited.

### `invalid`

HTTP 400. An argument breaks a rule: missing, of the wrong type, too long,
not one of the choices. `needs` names it. `GET /api/v1/actions` says what
each action takes.

### `https_required`

HTTP 400. The request came over plain `http` to a server whose
`[server] public_url` is `https`. Nothing of it was read. Send it to the
address in the message. When it was sent over `https`, the reverse proxy in
front says otherwise: have it set `X-Forwarded-Proto` to `https`. The message
says so when the request was forwarded, and the log names the proxy. A page
opened in a browser is redirected instead ([ADR 86](../adr/0086-signing-in-without-a-token.md)).

### `not_found`

HTTP 404. What the call names does not exist: a task, a machine, an app, a
delivery, an operation. What a rule of access hides from the caller answers
the same, also to a program that may change settings. An operation is kept for a day after it ends, and
not across a restart of the server.

### `unknown_action`

HTTP 404. No action has this id. `GET /api/v1/actions` lists the actions of
this server; an app's action is there only while the app is installed,
enabled and granted it.

### `state`

HTTP 409. The thing is not in a state that allows it: a task that already
ended, an app that is disabled, a delivery that is not dead nor uncertain.
Read it again before asking.

### `conflict`

HTTP 409. Someone changed the same records first. Asking again may succeed.

### `idempotency_conflict`

HTTP 409. The `Idempotency-Key` was already used by the same caller for
another action or other arguments. Use a new key for a different call.

### `dry_run_unsupported`

HTTP 400. The action cannot be tried without running it. The catalog says
which can (`dry_run: true`).

### `too_many`

HTTP 429. The caller asked for too many actions in a short time.
`retry_after` (and the `Retry-After` header) says when to ask again. Only
the first attempt over the limit is audited.

### `disabled`

HTTP 503. The module is switched off on this server; `needs` names the
setting the owner turns on (`[pool] enabled`, `[app_platform] enabled`,
`[comms] enabled`).

### `not_configured`

HTTP 503. No configured service can do it (nothing can restart workloads,
no audit log); `needs` says what is missing.

### `not_granted`

HTTP 403. The app was not granted the action. An operator updates the app
with that grant.

### `failed`

HTTP 502. It was tried and the far end failed (the cluster, the app, a
channel). Read the operation and the service before trying again.

### `unavailable`

HTTP 503. The store or the audit log could not be used. When the request
itself could not be recorded nothing was done; try again later.

## Answers to applications that sign people in with paapeOS

`/openid/token` and `/openid/userinfo` answer with the words of the protocol
([their table](api.md#openid-connect-provider)): `{"error", "error_description"}`.
Without [`[openid_provider]`](configuration.md#openid_provider) they answer `404`
with `not_configured`.

## Answers to a reverse proxy

`GET /forward-auth` ([its table](api.md#applications-behind-the-reverse-proxy))
answers with `{"error": "<word>"}` alone. A person may meet one when the proxy
passes it on:

| `error` | Status | What to do |
|---|---|---|
| `not_configured` | 404 | Write [`[forward_auth]`](configuration.md#forward_auth). |
| `not_a_proxy` | 403 | Name the proxy's address in `server.trusted_proxies`. |
| `unknown_host` | 403 | Give the host an entry in `[forward_auth.apps]`, or take the middleware off its router. |
| `sign_in_required` | 401 | Open the address in `sign_in` with a browser. |
| `not_found` | 404 | Nothing: `/.paapeos/` is reserved. |
| `unavailable` | 503 | The state store or the audit log could not be used. The server's log says why. |

`/login/continue` answers `403` with `browser_session_required` to a bearer
token: programs do not open applications this way. The desktop and phone
clients ask [`POST /api/v1/session/application`](api.md#applications-behind-the-reverse-proxy),
whose errors are listed there.
