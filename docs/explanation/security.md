# Security model

What paapeOS protects, from whom, and how; what it reads; and what it does
not do yet. The policy for reporting a vulnerability is in
[SECURITY.md](../../SECURITY.md).

```mermaid
flowchart LR
    reader["Reader<br/>(browser, CLI, agent)"] -->|token or session| guard{"Route guard<br/>public · read · act"}
    guard -->|read| usecases["Use cases<br/>(read ports)"]
    guard -->|act| action["Action use case"]
    action -->|1. check role, namespace, target| action
    action -->|2. record requested| audit[("Audit log")]
    action -->|3. patch| cluster["Cluster<br/>(Role with patch,<br/>allowed namespaces only)"]
    action -->|4. record result| audit
```

## Threat model

paapeOS is a control panel for one owner's lab. It is meant to be reached from a network the owner controls (a home LAN, a VPN), usually through a reverse proxy that terminates TLS. What it protects, and from whom:

| Asset | Who could want it | Protection |
|---|---|---|
| The inventory and the context for agents (`/api/v1/inventory`, `/api/v1/context`, `/context.md`, the MCP `lab_context` and `inventory` tools): host names, addresses, how to reach each machine, and whatever the owner's notes file says | anyone on the network, a compromised device, a web page the owner visits | `[auth] mode = "token"` |
| The live state: machines, workloads, alerts, app addresses | the same | `[auth] mode = "token"` |
| The workloads of every source | anyone who can call an action | operator token, `[actions.allowed_scopes]` per source, audit log |
| What workloads write to their logs (often secrets) | a viewer, an agent, anyone who reads a screen | logs for operators only, bounded, values that look like secrets redacted on the server, every read audited ([ADR 24](../adr/0024-neutral-workloads.md)) |
| API tokens | anyone who reads the configuration file | only hashes are stored; token files are read once |
| The server's reach on the network, through installed apps | an app's author, a manifest, an operator's mistake | apps off by default; the server contacts an app only at a host in `[app_platform] allowed_hosts`, checked on every call; no redirect to another origin; bounded answers ([ADR 14](../adr/0014-app-protocol.md)) |
| The front ends, through what an app sends | an app's author | blocks only, read as untrusted data: undeclared types, forms, internal links, non-web addresses and every command but a call of the app's own declared actions dropped, texts cut and cleaned |
| The photographs and files a person sends an app, and the pictures it shows them | an app's author, another person, whoever reads the server's state or logs | the bytes pass through in pieces and are written nowhere; what they are is told by the bytes; only the person's own request, with their key, reaches the app, and a picture is served to no cache and runs nothing ([below](#bytes-through-the-server), [ADR 87](../adr/0087-the-screen-language-of-an-app.md)) |
| The agent that reads the lab, through a text a service wrote (an alert, a repository, a task name) that gives it orders | whoever can write that text | the owner's rules and the live state are separate parts of the context, the second one fenced and escaped; MCP answers carry an `untrusted` key. A model can still be fooled: what it may do is limited by its token's role, and every action is audited |
| An app's secret | anyone who reads the state file | made at install, shown once; it reaches only the route where the app reads back what it was granted |
| A program's credential | anyone who reads the state file, a program that wants more | shown once, kept as a digest, checked at every request so a revocation takes effect at once; never a role above its issuer's ([ADR 22](../adr/0022-credentials-and-audience.md)) |
| The devices of the house, through the internal authority they trust | whoever can get a certificate issued by it, someone on the path when a device fetches it | paapeOS never reads, keeps or returns the authority's private key; its name constraints are checked and their absence is something to look at; the Trust page and `paapeos trust` show the fingerprint to compare through a channel already trusted, and the command line refuses when it differs from the signed-in session's ([ADR 33](../adr/0033-certificates-and-reach.md)) |
| Services that should stay in the house | anyone on the internet, through a route, a tunnel or a port forward nobody meant | every service is `house` unless an operator declares otherwise, with a reason, a confirmation, sign-in seen in front and an optional end; what publishes a service further is listed, and what paapeOS cannot read is "not known", never safe |
| One service of the house that is private to a person or shared with some | another person of the house, their devices and agents, an operator who has no business in it | a rule in `[access]`: the caller is answered from a view of the server that was never given the service ([below](#what-a-rule-of-access-cuts-and-what-it-cannot), [ADR 49](../adr/0049-access-to-services.md)) |
| An application behind the reverse proxy | anyone who reaches the proxy, another application under the same domain, a link sent to somebody signed in | the proxy asks paapeOS about each request, and what no entry names is refused; the browser holds a pass for one host, worth nothing without a live session and a grant, both asked for at every request ([below](#applications-behind-the-reverse-proxy), [ADR 85](../adr/0085-forward-authentication.md)) |
| Root on a machine of the pool | a task, which runs under the agent's account, or whoever took over the server | the agent has no privileges; two helpers of root exist only where the machine's administrator installed them. One upgrades the agent, to releases the project signed and no further than a limit root wrote ([ADR 53](../adr/0053-agent-upgrades.md)). The other installs the system's security updates and takes no input at all: a forged request gets them installed sooner, and nothing else ([ADR 56](../adr/0056-machine-packages.md)) |
| The lab's machinery, seen by a household member | a member's device, a curious member | the `member` role: only the routes the catalog opens to members, and in them only what is in the member's audience; `403` from the inventory, the context for agents and the audit log |

### Open mode exposes everything it reads

`[auth] mode = "open"` is the default so that earlier installations keep working. In it, **anyone who can reach the server reads every page, the JSON API, the inventory, the context for agents and every MCP read tool**, including the owner's notes file verbatim. paaped logs a warning at start and every page shows one. Use open mode only on a network where everyone may see all of that, and keep secrets and access instructions out of the notes file.

Even in open mode, actions need an operator token.

### Token mode

- Every route except `/healthz`, the interface's files (`/assets/*`, `/manifest.webmanifest`, `/sw.js`, `/offline`), the theme, language and refresh switches, `/api/v1/version` and the sign-in page needs `Authorization: Bearer <token>` or a browser session.
- Tokens are created by `paaped token new` (256 random bits). The configuration holds their SHA-256 hash, or the path of a file with the token (a Kubernetes Secret). Hashes and session keys are compared in constant time. A wrong bearer token is refused with 401 on any route.
- Refused tokens are audited (`session.open`, refused) with the address they came from, never what was sent, at most 10 a minute per address and 60 in all.
- Browser sessions: the sign-in form exchanges a token for a cookie that is `HttpOnly`, `Secure` and `SameSite=Strict`, with the `__Host-` prefix: no other application under the same parent domain can plant one. The cookie of a browser waiting to be approved has it too. The `Secure` attribute means signing in with a browser needs HTTPS (or `localhost`). A session lasts `session_hours`, with a cookie that goes when the browser closes; with "Remember this device", and only when `[state] path` keeps sessions across restarts, it renews itself as it is used, up to `remember_idle_days` without use and `remember_max_days` in all. The store keeps only SHA-256 digests of session secrets. A browser's secret is replaced every 15 minutes of use; the replaced one is accepted 60 more seconds for other tabs, and coming back later ends the session and is audited (`session.use`). A session ends when its token leaves the configuration, gets another hash or another role. Each one is listed under Devices (`/sessions`, `paapeos sessions`) and can be revoked there ([ADR 12](../adr/0012-remembered-devices.md)); a viewer sees only its own token's sessions of its role. One token keeps at most 32 sessions, ending its own oldest beyond that (`session.evict`); with 1024 open, new ones are refused. Signing in again in a browser ends the session it had.
- Signing in from another device ([RFC 8628](https://www.rfc-editor.org/rfc/rfc8628)): a device gets a secret device code and a short user code; a person signed in with a browser approves it with a `POST` and a CSRF token, granting at most their own role; granting operator needs their token typed again, and a browser is remembered only if they say so. What a session approved ends with it when it is found copied or revoked. Codes last 10 minutes, work once, are kept as digests and compared in constant time; the user code alone is never enough. An approval not collected yet ends with that session too. Requests are limited per address, or per /64 network of an IPv6 one (5 a minute, 3 waiting, the oldest giving way), and per approver; the address is the peer's, and `X-Forwarded-For` counts only from `[server] trusted_proxies`, and every request, approval, denial and expiry is audited. A program gets a credential of its own, `paapeos_device_…`, revocable like a session; `paapeos logout` revokes it on the server. A machine of the pool, whose credential has the role `machine`, never holds a session, sees or revokes one, or approves a device.
- Single sign-on (`mode = "oidc"`, [ADR 17](../adr/0017-single-sign-on.md)): paapeOS is an OpenID Connect relying party, never a provider. Authorization code flow with PKCE `S256`; a `state` bound to the browser by a `__Host-`, `SameSite=Lax` cookie and used once within ten minutes; a `nonce` in the ID token; the issuer checked in the metadata, in the answer (RFC 9207) and in the token; the ID token's signature checked against the provider's published keys with asymmetric algorithms only (`none`, HMAC and keys in the token's header refused), its audience, authorized party, expiry and issue time checked; the return address kept to a local path. A name belongs to the first subject that signs in with it; another subject with the same name gets a name of its own (`sso-` and a fingerprint). The role comes from one claim, and anyone in no listed group is refused (default deny), audited as `sso.sign_in`; refusals at the public callback and back-channel logout are recorded at most 10 a minute per address and 60 a minute in all, the first one over saying so. The result is an ordinary session, ended `reauthenticate_after_hours` after the sign-in (with every device it approved), when single sign-on is turned off or pointed elsewhere, when the owner changes the groups, the role claim or the name claim in the configuration, and by a signed back-channel logout. An account at the provider may belong to a person of the roster (`[people.<name>] accounts`, [ADR 84](../adr/0084-provider-accounts-belong-to-people.md)): the first sign-in with an address the provider says it verified binds the provider's subject to that person (audited as `sso_account_bound`), and from then on only that subject signs in by that address; one that is not verified, or is bound to another subject, is refused whatever its groups. That session has the person's name and the roster's role, checked at every request, and ends when the address, the person or their role changes, when an operator unlinks the account, or when the issuer or the client id changes, not after `reauthenticate_after_hours`. Addresses are shown in Settings and in the audit log to operators signed in as people, to nobody else, and never written to the server's log or an error page. The client secret comes from a file and is never logged. Every page keeps `form-action 'self'`: the button's answer is a page that moves on to the provider by itself, not a redirect after the form.
- The proof before a role that may act is granted (to a device, a program or somebody else's device) is one of three: a token of the file typed again; an authentication at the provider within the last five minutes, which its `auth_time` shows; or, only where the owner sets `[auth.oidc] confirm = "session"`, the same account chosen again at the provider. The first two show the person. The third shows that this browser holds the person's session at the provider, which a stolen paapeOS cookie does not; **it does not show that anybody typed a password**, so whoever sits at an operator's unlocked browser can let a device in as an operator. Every grant is listed on Devices and audited. A provider that cannot confirm an authentication, such as Google, leaves a token as the only proof by default. An account at the provider is given to a person (`people_add`, `people_set`, or going back to a version that had it) only after one of the same proofs, in a session it opened less than five minutes before: an operator's cookie alone, which may be a copy, gives nobody a way in that outlives it.
- Credentials of programs ([ADR 22](../adr/0022-credentials-and-audience.md)): an operator, or a person for an agent or a client of their own ([ADR 52](../adr/0052-what-a-program-of-ones-own-reads.md)), issues one with a name of its own, a kind, a role up to their own and an optional expiry; the token `paapeos_cred_<id>_<secret>` is shown once, the internal database keeps the SHA-256 of the secret, compared in constant time at every request, so a revoked one is refused at its next request. One ends with its issuer when they leave the roster or their role in it changes; the credential of somebody who signs in with a provider and is not in the roster does not end with their sign-in, so an operator revokes it when they lose their group. Names cannot collide with a token of the configuration, another credential, a provider's `sso-` names or a device-approved program (`<approver>/<name>`). Issuing and revoking are audited, before and after. Audit events say through which front end they came (`via`) and carry the caller's reason, which is untrusted text: cleaned, cut to 200 characters, shown as a quotation.
- Members: a member reaches only the routes the catalog opens to members; every other route answers `403`, so a new route is closed to them until opened on purpose, and a test walks the whole catalog as a member. The use cases then show a member only the sections and apps whose audience is `member`; an audience never lets anyone act who could not; only a rule of access does, on what it names. Services, apps, the media catalogue and media requests are open to members too and answered from the view cut by the [access rules](#what-a-rule-of-access-cuts-and-what-it-cannot), which holds only what a rule grants them.
- Every form that changes something carries a per-session CSRF token and is refused from another `Origin`. The JSON action endpoint accepts a browser session only with its CSRF token in `X-CSRF-Token`; the MCP action tool accepts bearer tokens only.

### What a rule of access cuts, and what it cannot

With rules under [`[access]`](../reference/configuration.md#access), each request is answered from a view of the server cut to its caller, chosen once, before any route: the providers, the registry, the apps, the installed apps and the agents the caller is not granted are not in it. A route or a tool added later is cut without knowing about it. A hidden id answers as one that does not exist, and an action on one service is decided by the rule that names it for the caller: `operate` lets a member act there and nowhere else, less keeps an operator from it ([which actions, and what stays with operators](../adr/0049-access-to-services.md#what-operate-means-for-whom-the-role-does-not-act)). Rules change with the settings: a saved change applies from the next request, and a stream of media that is running ends.

A program has what its person has: a device approved from their account always, an agent or an app they issued a credential for where the rule says `agents = true`. A program of nobody, an installed app reading with its own secret and a reader of an open server get nothing of what has a rule.

What a rule does **not** do:

- **It does not close the product**, unless its reverse proxy [asks paapeOS](#applications-behind-the-reverse-proxy). paapeOS does not stand in front of it. Whoever knows its address reaches it, and it decides by itself who gets in. Some products have accounts of their own, some have one login for everyone, and some ask nobody to sign in; the column "Accounts" of [the adapters reference](../reference/adapters.md#summary), `/api/v1/adapters` and the service's page in Settings say which. For one that does not tell people apart, keep its address off the networks of whoever should not use it, or [put it behind your identity provider](../how-to/put-apps-behind-the-same-provider.md). A plain link, and a service of the `web` adapter, are an address and nothing more.
- **It does not silence other services.** An alert, a health check, a workload, a container, a machine, a DNS record or an update may carry the name of a hidden service, because a service the reader does see says it. Hide that one too, or grant only some of its capabilities (`only`).
- **It does not cut what the owner wrote**: the inventory, the links of `[topology]`, the names under `[network]` and the notes file are given whole to whoever reads the lab.
- **It does not keep it from who administers the server.** Operators find every service in Settings and may change the rules, which is audited. An agent or an app that `[settings] agents` names does not administer it: what a rule hides from it answers as if it did not exist, also when it tries to change or remove it.
- **It does not call back what was sent.** A message already delivered to a channel, the copy of it in the notification centre included, stays. A notification of an event is left out once a rule hides what it is about.

Events are checked one by one against the rules in force when they are told: the log, a stream that was already open, a notification when it is delivered and again when it is read, and the messages of `[[comms.events]]`. An audited action names what it acted on in free text, so whoever has anything hidden from them reads, in the events and in the audit log, only the actions they carried out; an operator who administers the server reads the whole audit log. Whoever reads it, the text of a change to the people or to these rules is told only to an operator signed in as a person: a client, an agent or a viewer reads that such a setting changed, when, and by whom. Subscribers known only by their groups at the identity provider are not in `[people]`, so what has a rule is notified to them only when the rule names them.

### Applications behind the reverse proxy

With [`[forward_auth]`](../reference/configuration.md#forward_auth) a reverse proxy asks paapeOS about each request to an application ([ADR 85](../adr/0085-forward-authentication.md)).

- Only a peer in `server.trusted_proxies` is answered, only about hosts an entry names, and `200` is given in two cases: a path the entry skips, and a person whose session lives and who is granted `open` now. The route stands outside the layers that answer or refuse by themselves, and reads no bearer token.
- The session cookie never reaches an application. The browser gets a pass for one host, in a `__Host-` cookie, for a ticket that works once, for a minute, only in the browser that asked. No cookie is set for a parent domain.
- Signing out, **Revoke**, removing a person and a change of role or of a rule count at the next request. What is already open (a web socket, a film, a download) goes on.
- Each entry is audited (`forward_auth_enter`: who, which application, from where), at most 10 a minute from one address and 60 in all.

What it rests on, which paapeOS cannot see:

- **Nothing else reaches the application.** At its internal address it answers anybody, and one that trusts `Remote-User` believes anybody.
- **The proxy removes `Remote-*` from what the browser sent**, also written with `_` or `.`, and refuses when paapeOS does not answer. The configuration in [the guide](../how-to/put-apps-behind-the-same-provider.md#2-tell-the-proxy-to-ask) is tried against a real proxy.
- **The state file is the server's alone.** It holds the key of the passes and the ids of the sessions: whoever reads it, or a copy, can enter the applications as anybody signed in.

### Actions

- There is one action on workloads: a rolling restart. It needs the `operator` role, a scope allowed for that source in `[actions.allowed_scopes]` (empty by default, so off; the older `restart_namespaces` still applies to every source), a source whose adapter can restart (the Docker adapter cannot), and for Kubernetes a role that grants `patch` in that namespace, which the shipped manifests do not.
- Reading a workload's logs is not an action but is treated like one: operators only, bounded (lines, bytes, one day), redacted, recorded in the audit log as `workload.logs` before the logs are read, and counted in the 10 actions a minute. The redaction is a heuristic that hides the usual shapes of secrets, not every secret a program can print.
- Reasons, event messages and log lines are written by workloads and their sources: control and direction characters are removed, every front end shows them as text, and the MCP tools mark them `untrusted`.
- Every attempt is recorded in the audit log (who, when, what, outcome), refusals included. An attempt is recorded before anything changes; if it cannot be recorded, nothing is done.
- Without `[state] path`, the audit log is kept in memory and lost on restart. It holds the latest 10 000 events, and refusals are dropped before real actions, so a caller that only gets refused cannot push actions out of it.
- Each caller may ask for 10 actions a minute, refusals included; beyond that the API answers 429 and only the first attempt over the limit is recorded. Any signed-in caller, a viewer too, can reach the action endpoints, so without the limit it could write audit events as fast as it can send requests. The file log keeps every event, so its growth is bounded by this rate ([configuration](../reference/configuration.md#state)).

### Bytes through the server

A form of an app may send it a photograph or a file, and a card may show a picture of the app's.

- Only a person who may run the action sends one, with the session's token or a bearer token, as for any action. Nobody, and no program without its person's apps, may.
- What a file is comes from its first 512 bytes: a JPEG, PNG or WebP picture, a PDF, or text. The name, the extension and the type a device or an app claims decide nothing. An archive, a program, a page of HTML and an SVG are refused before the app is called.
- paapeOS holds one piece of at most 256 KiB of a file, one file at a time for a person and four for the server, and never writes one: not in the state, a log, a cache or a temporary file, and neither a name nor the app's handle for it. The audit log says who sent what kind of file, of what size, to which app and action, and how it ended; of a personal action, less.
- A file that is cut, by its size or by a device that went away, breaks the call to the app: it never looks whole.
- A picture is asked of the app for each person who looks, with that person's key, and kept for none. It is served only when its bytes are a JPEG, PNG or WebP of at most 2 MiB, with `Cache-Control: no-store`, `nosniff`, a policy that runs nothing and no use from another site.
- paapeOS does not take out what a camera wrote in a photograph (the place, the hour), and cannot make an app forget what it was sent.

### Trusting the house's authority

A device that does not trust the house yet fetches its authority over a connection it cannot check, so someone on the path could hand it another one. `/trust`, `/trust/house.crt`, `/trust/house.mobileconfig` and `GET /api/v1/trust` are public on purpose (a device not signed in must reach them) and give public data only: the certificate, its subject, end and fingerprint, which also names the house's domains and networks when it carries name constraints. The fingerprint is shown to compare through a channel already trusted: a signed-in device's Certificates page, the page that approves a new device's sign-in, `paapeos trust status`. `paapeos trust install`, and `paapeos login` at a house this computer does not know, ask for the authority without checking who answers and send no credential with it. They refuse when the certificate's fingerprint differs from the one the server gives, or from the one the signed-in session gives, and then ask the person to confirm it (or `trust` takes `--fingerprint`). The session vouches for the authority only over a connection checked without it. The desktop client asks the same question in its window. What remains: a person who confirms without comparing, on a phone or here, is not protected.

### Applying a reach

Off unless `[exposure] apply = true`. An operator, confirmed, throttled, audited before and after (`exposure.apply`, `exposure.undo`). The change is shown first; after it, the service's address and paapeOS's own are checked from the server, and the objects are put back when one stops answering. An address allow-list is refused unless the proxy is seen to keep the client's address. Opening a service (`exposure.declare`) changes no network.

## What paapeOS reads

- On Kubernetes it asks for `get` and `list` on nodes, deployments, statefulsets, daemonsets, cronjobs, jobs, persistent volume claims, services, ingresses and Longhorn volumes, and `patch` on workloads only when the owner grants it for restarts, per namespace. It never reads Secrets or ConfigMaps. The comments of `deploy/kubernetes/paapeos.yaml` say what each resource is read for.
- For ADR 33 it lists cert-manager's `certificates`, `issuers` and `clusterissuers`, and gets the one ConfigMap an owner names for the authority's certificate. It never reads a Secret, so never an authority's key. It asks each service's address once, without credentials (`[exposure] probe`), and reads its certificate with a handshake that sends nothing else.
- With the adapter `acme` (ADR 55) it holds private keys: its account's at the authority and each certificate's. They are only in files under the `state_dir` you name, mode 0600, never in the store, a log, an answer or the audit log. Whoever copies that directory can speak for the certificate's names until it ends, so its backups need the same care. The secret that writes the DNS record is a `token_file` as any other; prefer one that can write only `_acme-challenge` names.
- It holds no credential for the password vault and cannot read what is in it.
- It makes no outbound request except to the providers in your configuration. The Hugging Face provider, when configured, calls `huggingface.co`.
- Every answer carries a content security policy that allows scripts only from the server itself (the service worker and the line that installs it, [ADR 5](../adr/0005-installable-app-and-service-worker.md)) and no inline script or style, plus `nosniff`, `Referrer-Policy: same-origin` and `Cache-Control: no-store` (files of the interface excepted). Preference cookies (language, theme, refresh) hold no secret and are not `Secure`, so they keep working on a server reached over plain HTTP; the session cookie is `Secure`.

## What it does not do yet

- No accounts of its own: people are API token holders, or the people of an OpenID Connect provider. Groups are read at sign-in, and a sign-in is trusted for `reauthenticate_after_hours` (a week by default): then the session, and every device it approved, ends, and the next sign-in reads the groups again. A change of group at the provider therefore applies within that time; a back-channel logout ends sessions at once, but providers send one when a session ends at the provider, not when a group changes. A change of the mapping in the configuration ends the sessions at their next request.
- No rate limiting of wrong tokens on the sign-in form (tokens are 256-bit random values, so guessing is not practical). A valid token may open at most 10 sessions a minute, and keep at most 32.
- No check of the `Host` header against an allow-list: a DNS-rebinding page can read an open-mode server. Token mode is not affected.

Do not expose paapeOS to the internet.

## Where each rule lives

| Rule | Code |
|---|---|
| Who the caller is (token, then session cookie) | `paapeos-web`, `auth` and the `identify` middleware |
| Single sign-on: the flow and every check of the provider's answer | `paapeos_app::sso` (the network: `paapeos_providers::oidc`) |
| Which routes need what (`public`, `read`, `act`) | `paapeos_web::routes::catalog`, listed in [the API reference](../reference/api.md#routes) |
| Who reaches one service or link | `paapeos_core::access` (the rule), `paapeos_app::access` (the view), chosen in `paapeos-web`, `access_view` |
| Who may act, where, and the audit | `paapeos_app::Service::restart` |
| Security headers on every answer | `paapeos-web`, `lib.rs` (`CONTENT_SECURITY_POLICY`) |
| Redirects only to the same host, never to `http` | `paapeos_providers::http::client` |
| What an app may read, run and notify; its answers read as untrusted data | `paapeos_app::apps` (`Apps`, `sanitize`) |
| An app's calls: time, size, JSON only, one origin | `paapeos_providers::app_protocol` |
| A file on its way to an app, and a picture back | `paapeos_app::apps` (`files`), `paapeos_core::files::sent_kind` |
| Who is notified of what | `paapeos_app::events::Notifier` |
| Tokens only from files, never ignored in silence | `paapeos_providers::registry` (`TokenUse`) |

The decisions behind these rules are [ADR 4](../adr/0004-actions-with-tokens-and-audit.md)
(tokens, roles, audit) [ADR 5](../adr/0005-installable-app-and-service-worker.md) (the only scripts)
and [ADR 11](../adr/0011-copy-buttons.md) (copy buttons, from the same script).
