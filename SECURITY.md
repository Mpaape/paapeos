# Security

## Threat model

paapeOS is a control panel for one owner's lab. It is meant to be reached from a network the owner controls (a home LAN, a VPN), usually through a reverse proxy that terminates TLS. What it protects, and from whom:

| Asset | Who could want it | Protection |
|---|---|---|
| The inventory and the context for agents (`/api/v1/inventory`, `/api/v1/context`, `/context.md`, the MCP `lab_context` and `inventory` tools): host names, addresses, how to reach each machine, and whatever the owner's notes file says | anyone on the network, a compromised device, a web page the owner visits | `[auth] mode = "token"` |
| The live state: machines, workloads, alerts, app addresses | the same | `[auth] mode = "token"` |
| The workloads of the cluster | anyone who can call an action | operator token, `[actions] restart_namespaces`, audit log |
| API tokens | anyone who reads the configuration file | only hashes are stored; token files are read once |

### Open mode exposes everything it reads

`[auth] mode = "open"` is the default so that earlier installations keep working. In it, **anyone who can reach the server reads every page, the JSON API, the inventory, the context for agents and every MCP read tool**, including the owner's notes file verbatim. paaped logs a warning at start and every page shows one. Use open mode only on a network where everyone may see all of that, and keep secrets and access instructions out of the notes file.

Even in open mode, actions need an operator token.

### Token mode

- Every route except `/healthz`, the interface's files (`/assets/*`, `/manifest.webmanifest`, `/sw.js`, `/offline`), the theme, language and refresh switches, `/api/v1/version` and the sign-in page needs `Authorization: Bearer <token>` or a browser session.
- Tokens are created by `paaped token new` (256 random bits). The configuration holds their SHA-256 hash, or the path of a file with the token (a Kubernetes Secret). Hashes and session keys are compared in constant time. A wrong bearer token is refused with 401 on any route.
- Browser sessions: the sign-in form exchanges a token for a cookie that is `HttpOnly`, `Secure` and `SameSite=Strict`. Sessions live in memory and end after `session_hours` or a restart. The `Secure` attribute means signing in with a browser needs HTTPS (or `localhost`).
- Every form that changes something carries a per-session CSRF token and is refused from another `Origin`. The JSON action endpoint accepts a browser session only with its CSRF token in `X-CSRF-Token`; the MCP action tool accepts bearer tokens only.

### Actions

- There is one action: a rolling restart of a Deployment, StatefulSet or DaemonSet. It needs the `operator` role, a namespace listed in `[actions] restart_namespaces` (empty by default, so off), and a Kubernetes role that grants `patch` in that namespace, which the shipped manifests do not.
- Every attempt is recorded in the audit log (who, when, what, outcome), refusals included. An attempt is recorded before anything changes; if it cannot be recorded, nothing is done.
- Without `[state] path`, the audit log is kept in memory and lost on restart.

## What paapeOS reads

- On Kubernetes it asks for `get` and `list` on nodes, deployments, statefulsets, ingresses and Longhorn volumes, and `patch` on workloads only when the owner grants it for restarts. It never reads Secrets or ConfigMaps.
- It holds no credential for the password vault and cannot read what is in it.
- It makes no outbound request except to the providers in your configuration. The Hugging Face provider, when configured, calls `huggingface.co`.
- Every answer carries a content security policy that allows scripts only from the server itself (the service worker and the line that installs it, [ADR 5](docs/adr/0005-installable-app-and-service-worker.md)) and no inline script or style, plus `nosniff`, `Referrer-Policy: same-origin` and `Cache-Control: no-store` (files of the interface excepted). Preference cookies are `Secure` and hold no secret.

## What it does not do yet

- No OpenID Connect or per-user accounts: identities are API tokens.
- No rate limiting of the sign-in form (tokens are 256-bit random values, so guessing is not practical).
- No check of the `Host` header against an allow-list: a DNS-rebinding page can read an open-mode server. Token mode is not affected.

Do not expose paapeOS to the internet.

## Reporting a vulnerability

Open a private security advisory on the GitHub repository. Please do not open a public issue for a vulnerability.
