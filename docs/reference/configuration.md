# Configuration reference

paapeOS reads one TOML file, given by `paaped --config <path>` or the
`PAAPEOS_CONFIG` variable (default `/etc/paapeos/config.toml`). Every section
is optional; a module whose service is missing says "not configured".

[`config.example.toml`](../../config.example.toml) has every section with
comments, and a test parses it, so it always matches this page.

## Rules for the whole file

- **Unknown keys are errors**, in every section, so a typo fails at start
  instead of being ignored. `paaped --config <file> --check` validates a file
  and exits; an error names the key or the service. Where the server runs, it
  is checked [with the settings saved in it](#checking-a-new-file) too.
- **Addresses** (`url` keys) start with `http://` or `https://`.
- **Secrets never go in the file.** Keys ending in `_file` name a file whose
  content is the secret; API tokens are stored as SHA-256 hashes.
- **Some keys can also be changed from paapeOS itself** (the settings
  screens, `paapeos settings`, the action catalog). paapeOS never writes
  this file: what is changed there is kept in the `[state]` store and laid
  over the file, through the same checks as `--check`. See
  [Settings changed here](#settings-changed-here).
- The file is split between the layers that read it
  ([architecture](../explanation/architecture.md)): `[server]` and `[auth]`
  are read by the web interface, `[http]` by the adapters, `[state]` by the
  state store, and everything else by the kernel.

| Section | Read by | Purpose |
|---|---|---|
| [`[server]`](#server) | `paapeos-web` | Listen address, title, language, refresh |
| [`[http]`](#http) | `paapeos-providers` | Time limit and certificate authorities for the adapters |
| [`[auth]`](#auth) | `paapeos-web` | Open, token or oidc mode, API tokens, sessions, single sign-on |
| [`[actions]`](#actions) | `paapeos-core` | Which actions are allowed, and where |
| [`[state]`](#state) | `paapeos-store` | The audit log and health history file |
| [`[[services]]`](#services) | `paapeos-core`, `paapeos-providers` | The service registry |
| [`[[apps]]`](#apps) | `paapeos-core` | Web apps that are not discovered |
| [`[[agents]]`](#agents) | `paapeos-core` | Long-running AI agents |
| [`[[topology.links]]`](#topologylinks) | `paapeos-core` | Connections between inventory devices |
| [`[[inventory]]`](#inventory) | `paapeos-core` | Machines and devices, as you describe them |
| [`[network]`](#network) | `paapeos-core` | DNS servers to compare, and whether the network measures itself |
| [`[context]`](#context) | `paapeos-core` | Notes for the context document for agents |
| [`[interface]`](#interface) | `paapeos-core` | The default theme, the sections' order and visibility |
| [`[settings]`](#settings) | `paaped` | What may be changed from paapeOS itself |
| [`[people]`](#people) | `paaped`, `paapeos-web` | People with no token, and the role and name people read |
| [`[access]`](#access) | `paapeos-core` | Who may discover, open, read or operate one service, app or link |
| [`[providers]`](#providers-deprecated) | `paapeos-providers` | Deprecated; read as `[[services]]` |

## `[server]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `listen` | string | `"0.0.0.0:8080"` | Address and port to listen on. |
| `title` | string | `"paapeOS"` | Name shown in every page title and above the overview. |
| `default_lang` | `"en"`, `"es"`, `"pt"` | `"en"` | Language used when the browser asks for none of the supported ones. |
| `refresh_seconds` | integer | `30` | Seconds between automatic page refreshes; `0` turns it off. Each reader can also turn it off. |
| `deadline_seconds` | integer | `3` | Seconds a page waits for its data (at least 1). When they take longer, the page says it is still loading and asks again; the load goes on meanwhile. |
| `public_url` | string | none | The address people use to reach paapeOS, such as `https://paapeos.example.org`: an `http://` or `https://` address, which may end with a path. Starts the links to approve a device that signs in from another one, their QR code, and the enrolment page's installer lines. Without it they start with the request's `Host`, and `X-Forwarded-Proto` when a reverse proxy sets it. When it is `https`, a page opened over `http` is redirected here and every other request over `http` is refused with [`https_required`](errors.md#https_required), except `/healthz` and what this machine asks itself: the reverse proxy has to set `X-Forwarded-Proto`. |
| `trusted_proxies` | list of IP addresses or networks | `[]` | The reverse proxies in front of paapeOS, such as `["192.0.2.1"]`, or the networks they get their addresses from, such as `["198.51.100.0/24"]`: list only a network where nothing but the proxy can reach paapeOS. Only a request from one of them may say in `X-Forwarded-For` where its client is (read from the right, up to the first entry that is not one of these); any other request is taken to come from the address that opened the connection. Used by device sign-in to show where a request came from and to count its limits. |
| `local_networks` | list of IP addresses or networks | loopback, `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `169.254.0.0/16`, `fc00::/7`, `fe80::/10` | The networks whose devices count as local: a request to sign in from one of them has a verification code of two digits, from anywhere else one of six, and only they are told that no signed-in device can approve ([ADR 86](../adr/0086-signing-in-without-a-token.md)). Listing some replaces the default; leave out a network for guests. It gives nobody access. |
| `shell` | boolean | `false` | The visual shell, a desktop and a phone drawn from the API, at `/shell` ([ADR 27](../adr/0027-visual-shell.md)). Off: every shell route answers 404 and the current interface is unchanged. |

## `[http]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `timeout_seconds` | integer | `5` | Time limit for each request to a service (at least 1). |
| `extra_ca_files` | list of paths | `[]` | Extra certificate authorities (PEM) to trust, such as an internal CA. The built-in web roots are always trusted; verification cannot be turned off. |

## `[auth]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `mode` | `"open"`, `"token"`, `"oidc"` | `"open"` | `open`: anyone who reaches the server reads everything; actions still need an operator token. `token`: every route that is not public needs a token or a browser session. `oidc`: as `token`, and people may also sign in with an OpenID Connect provider, configured in `[auth.oidc]`. |
| `session_hours` | integer | `12` | How long a browser stays signed in when the device is not remembered, from 1 to 9600. |
| `remember_idle_days` | integer | `30` | How long a remembered device stays signed in without being used, from 1 to `remember_max_days`. Each use starts it again. After it the device is signed out, and one button there opens the session again until `remember_max_days`; a program's credential ends. |
| `remember_max_days` | integer | `90` | The longest a remembered device stays signed in, used or not, from 1 to 400 (browsers keep a cookie 400 days at most). Also how long a program signed in with `paapeos login` keeps its credential at most. |
| `tokens` | list of tables | `[]` | The API tokens, as `[[auth.tokens]]` below. Token mode needs at least one, or `[state] path`: people are then let in without a token, the first by `paaped approve` ([how](../how-to/sign-in-for-the-first-time.md)). |

Sessions are kept in the `[state]` file when `path` is set: they survive a
restart, and a browser let in for more than today can stay
signed in up to `remember_max_days`, renewed as it is used. Without `path`
they are kept in memory: every session lasts `session_hours` or until the
server restarts, and the sign-in page offers nothing longer. A session ends
when the token it was opened with leaves the configuration, gets another
hash or another role. See [stay signed in on your
devices](../how-to/stay-signed-in.md) and [ADR
12](../adr/0012-remembered-devices.md).

### `[[auth.tokens]]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Who holds the token; what the audit log records. Letters, digits, `-`, `_` and `.`, at most 64, unique. |
| `role` | `"member"`, `"viewer"`, `"operator"` | yes | `member` sees only the sections, apps and screens shown to members ([ADR 22](../adr/0022-credentials-and-audience.md)), never the inventory, the context for agents nor the audit log; `viewer` reads; `operator` reads and acts. |
| `sha256` | string | one of the two | The SHA-256 of the token, 64 hexadecimal digits (`paaped token new` prints it). |
| `token_file` | path | one of the two | A file whose content is the token itself (at least 24 characters), read once at start. |

See [token sign-in](../how-to/enable-token-login.md).

### `[auth.oidc]`

Single sign-on with an OpenID Connect provider ([ADR
17](../adr/0017-single-sign-on.md)). Only with `mode = "oidc"`, and required
by it. `paaped --check` checks it and reads the secret file; the provider
itself is first reached when someone signs in.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `provider_name` | string | required | The provider's name on the button, "Sign in with …". 1 to 40 characters. |
| `issuer` | URL | required | The issuer identifier, exactly as the provider's metadata writes it. `https://`; plain `http://` only for `localhost`, `127.0.0.1` or `[::1]`, and then every endpoint its metadata names must be `https` or on this machine too. |
| `client_id` | string | required | paapeOS's client id at the provider. |
| `client_secret_file` | path | none | A file holding the client secret, read at start and sent only to the token endpoint (HTTP Basic). Leave it out for a public client. A secret is never written in this file. |
| `redirect_url` | URL | `server.public_url` + `/login/sso/callback` | Where the provider sends browsers back; register it at the provider. Must end in `/login/sso/callback`. Required when `server.public_url` is unset. |
| `scopes` | list of strings | `["profile", "email"]` | Scopes asked for besides `openid`, which is always asked for. Many providers need `groups` for the role claim. |
| `role_claim` | string | `"groups"` | The claim that gives the role: a name, or a dotted path into nested claims (`realm_access.roles`). A name that exists as it is wins over a path. |
| `operator_groups` | list of strings | `[]` | Values of the role claim that make someone an operator. |
| `viewer_groups` | list of strings | `[]` | Values of the role claim that make someone a viewer. |
| `member_groups` | list of strings | `[]` | Values of the role claim that make someone a member ([ADR 22](../adr/0022-credentials-and-audience.md)). Anyone in none of the three lists is refused, unless their address is an account of a person ([`[people]`](#people)). At least one list must name a group, or one person have an account: otherwise the server does not start, and `--check` warns. Someone in several gets the highest role. Setting it ends the sessions opened with the provider before, as changing the other lists does. |
| `name_claim` | string | `"preferred_username"` | The claim that names the person in paapeOS and its audit log. When it is missing, the subject is used; when it is not a plain name (letters, digits, `- _ . @`, at most 64, not starting with `sso-`), `sso-` and a fingerprint of the subject. A name belongs to the first subject that signs in with it (kept in `[state]`); another subject with the same name gets `sso-` and a fingerprint of its own subject. A name that is also an API token's is refused, and a token given a signed-in name later ends that name's sessions. |
| `userinfo` | boolean | `false` | Also read the userinfo endpoint, for providers that leave groups out of the ID token. |
| `confirm` | `"authentication"`, `"session"` | `"authentication"` | What proves that a person is at the provider now, before a program gets a role that may act, a device is invited or an account is added ([ADR 84](../adr/0084-provider-accounts-belong-to-people.md)). `authentication`: they signed in there again, and the token's `auth_time` says so; a provider whose metadata lists its claims without `auth_time` cannot confirm it, so the pages say that and take a password, a token of the file, or an approval from the server, instead. `session`: they chose the same account there again within five minutes. That proves that this browser holds their session at the provider, not that they typed a password: whoever sits at an administrator's unlocked browser can do it too. |
| `reauthenticate_after_hours` | integer, 1–9600 | `168` | How long one sign-in with the provider is trusted, for somebody known by their groups; not for a person signed in by one of their `accounts`. A session it opened, remembered or not, and every device that session approved, ends this long after the sign-in, whatever `remember_max_days` says; the person then signs in with the provider again, which reads their groups again. A change of group at the provider reaches paapeOS within this time. |
| `logout` | boolean | `true` | After signing out of paapeOS for good (**Sign out and forget this device**, or a browser that is not remembered), offer a link to sign out at the provider too, when it supports RP-initiated logout. Register `<base>/login` as a post-logout redirect URL at the provider. |

Sessions opened with the provider are the sessions above: remembered or
not, listed on the Devices page, revoked there or with `paapeos sessions`.

A person of [`[people]`](#people) whose `accounts` list the address of who
signed in is that person, with the role given there, whatever their groups
say. Such a session has the limits of every session, and ends, with the devices
it approved, when the address is taken out, the account is unlinked, the person
leaves or changes role, the issuer or the client id changes, or the provider
sends a back-channel logout. `GET /login` at another host name, but for
`localhost`, goes to the host of `redirect_url`, where the provider comes back
to.

Those of somebody known by their groups end `reauthenticate_after_hours` after the sign-in at the provider (and
so do the devices they approved), when single sign-on is turned off or
pointed at another issuer or client id, when `operator_groups`, `viewer_groups`, `role_claim` or
`name_claim` change (their role came from the old mapping), and when the provider sends a back-channel logout to
`/login/sso/logout`. See [sign in with an identity
provider](../tutorials/sign-in-with-an-identity-provider.md).

## `[actions]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `allowed_scopes` | table of lists of strings | `{}` | Per source: the `[[services]]` id of a service that runs workloads, and the scopes (Kubernetes namespaces, Compose projects) whose workloads an operator may restart there. Empty switches restarting off. Each key and scope must be a plain name (letters, digits, `-`, `_`, `.`). |
| `restart_namespaces` | list of strings | `[]` | **Deprecated** (still read): namespaces whose workloads an operator may restart, in every source. `paaped --check` warns about it; write `allowed_scopes` instead. Each must be a valid namespace name. |

```toml
[actions.allowed_scopes]
cluster = ["apps", "media"]   # the [[services]] id of the cluster
```

`paaped --check` also warns about a key of `allowed_scopes` that is not a
service that runs workloads. A source restarts only what its adapter can:
the Docker adapter is read-only. See [allow the restart action](../how-to/allow-restart.md)
and [ADR 24](../adr/0024-neutral-workloads.md).

## `[home]`

Which smart-home devices may be acted on ([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)). Without it the home is read-only.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `allow` | list of strings | `[]` | Device ids (`light.kitchen`) or whole domains (`light.*`) an operator may act on. A lock, an alarm, a door, a gate, a garage door or a window (a cover that is not a blind) is reached only by its exact id, never by a domain, and every action on it must be confirmed. Anything else is refused when the file loads. |
| `people` | list of strings | `[]` | People who are not operators and may still switch what `allow` names, each by the name they sign in with ([ADR 31](../adr/0031-household-people.md)); a member also needs the `home` section to be shown to them. Never a lock, an alarm or a door: those stay an operator's. |

A member sees the home only when `[[sections]]` declares a section with id
`home` whose `audience` is `member` and whose readers, if it names any,
admit them; the same for `games` and `projects`. Readers named there narrow viewers too.

## `[state]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `path` | path | none | The redb file for what the server keeps: the audit log, the health history, a day and a month of a few numbers, the browser sessions, the event log, notifications and subscriptions, and, when they are on, the machine pool (machines, credentials, tasks) and installed apps (their secrets, grants and manifest revisions). Without it all of that is kept in memory and lost on restart; the server warns at start, once more for the pool and for the app platform. One process at a time may open it. A file from an earlier release gains the tables it lacks when it is opened. Back it up and keep it private: it holds credentials. |
| `history_days` | integer | `7` | Days of health history to keep; `0` keeps none. While it is above `0` the server also keeps [a day and a month of a few numbers](../explanation/architecture.md#what-is-kept-of-the-numbers), whatever its value. Health and what needs attention are sampled in the background only while this is above `0`, `[app_platform] enabled` is on, or a rule of [`[[comms.events]]`](#commsevents) sends `health` or `attention`. |
| `sample_seconds` | integer | `60` | Seconds between two health samples of every service (at least 10). |

The audit log in the file keeps every event: nothing prunes it. Each caller
may ask for at most 10 actions a minute, refusals included, and only the
first attempt over that is recorded, so one token adds at most 11 events a
minute (a few hundred bytes each). To start a new log, stop paaped and move
the file away; the health history starts again with it. In memory the log
keeps the latest 10 000 events, and a refusal is dropped before any event
of an action that was requested, succeeded or failed.

## `[pool]`

The machine pool (ADR 9, ADR 10): machines join with a single-use enrolment
token and run tasks; each task declares what it needs and the scheduler picks
the machine. Off by default. Submitting a task runs a command on a machine,
so `enabled = true` is refused unless `[auth] mode = "token"` (or `"oidc"`). Keep `[state]
path` set: without it machines, credentials and tasks are lost on restart.
How the timings below play together:
[the pool and its scheduler](../explanation/pool-and-scheduler.md); a first
walk through: [add a machine to the pool](../tutorials/add-a-machine-to-the-pool.md).

| Key | Type | Default | Meaning |
|---|---|---|---|
| `enabled` | boolean | `false` | Whether the pool's routes answer and the scheduler runs. Off, the lists answer `{"enabled": false}` and every other pool route refuses with `disabled`. |
| `enrolment_ttl_seconds` | integer | `900` | How long an enrolment token is valid when its creator does not say (60 to 604800). |
| `task_log_bytes` | integer | `1048576` | Most output kept per task, oldest dropped first (at least 65536). |
| `artifact_bytes` | integer | `4294967296` | Most bytes of artifacts kept per task, the files a task leaves in the directory its request names (`artifacts`), kept in `<[state] path>.artifacts/` ([ADR 29](../adr/0029-studio.md)); at least 1048576. |
| `bundle_bytes` | integer | `1073741824` | Largest input bundle the server takes (at least 1048576). Bundles are kept in `<[state] path>.bundles/`; without `[state] path` they live in memory, at most 64 MiB each and 256 MiB together. |
| `bundles_total_bytes` | integer | `8589934592` | Most bytes of all input bundles together, half-sent ones included (at least 1048576). |
| `bundle_days` | integer | `30` | A bundle nobody sent, fetched or needed for this many days is removed (at least 1); never one that an unfinished task names. |

### `[pool.timing]`

Seconds. `lease_seconds` is at least twice `heartbeat_seconds`;
`lease_margin_seconds` at least `heartbeat_seconds`; `stale_after_seconds`
more than `heartbeat_seconds`; `offline_after_seconds` more than
`stale_after_seconds`; `poll_seconds` less than `lease_seconds`;
`dispatch_timeout_seconds` at least `lease_seconds`.

| Key | Default | Meaning |
|---|---|---|
| `heartbeat_seconds` | `10` | How often an agent sends a heartbeat. |
| `lease_seconds` | `45` | How long a lease lasts after each renewal; an agent kills an attempt it could not renew in time. |
| `lease_margin_seconds` | `30` | After a lease ran out, how long before the attempt is treated as gone and another may start. |
| `stale_after_seconds` | `35` | How old a machine's newest sample may be for it to take new work. |
| `offline_after_seconds` | `120` | How long without contact before a machine is offline. |
| `reserve_timeout_seconds` | `120` | How long a reserved attempt may wait for its machine to fetch it. |
| `dispatch_timeout_seconds` | `60` | How long a fetched attempt may wait for its agent to start it after the last heartbeat that held it: an agent that fetches inputs keeps the attempt with every heartbeat, and gives it up when its lease runs out without one. |
| `poll_seconds` | `25` | The longest an agent's request for work is held open. |
| `aging_seconds` | `600` | How long a waiting task waits before it climbs one priority class. |
| `hold_after_seconds` | `900` | How long a task that fits nowhere waits before a machine is held for it. |

### `[pool.install]`

The one-line installers ([ADR 43](../adr/0043-installers.md),
[reference](install.md)): `/install` and `/install.ps1`, and the line for
each system on the enrolment page. The first time a script is asked for,
the server reads `<releases>/v<version>/SHA256SUMS` and its Sigstore
bundle, and checks that the release workflow of `repository` signed it;
without that, no script is served and the page says why.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `enabled` | boolean | `true` | Whether the scripts are served and the enrolment page shows the lines (with `[pool] enabled`). |
| `releases` | string | the project's releases on GitHub | Where the release files are, one directory per version (`v0.12.0/`): a mirror for a network without internet access. The project's [index of apps and programs](update-index.md#where-the-projects-index-is-and-a-mirror-of-it) and its files are read from there too, whether or not `enabled` is on. `http://` is allowed for a mirror; the signature is checked either way. No `user:password@`: the address is written into the public scripts. |
| `repository` | string | the project's | `owner/name` of the repository whose release workflow must have signed, the project's index included. |
| `version` | string | this server's | The version of the agent the scripts install. |

### `[pool.power]`

When a machine's battery or heat keeps new tasks away from it; what it
already runs goes on. By default only phones (machines whose agent joined
with `--phone`, or runs on Android) are ruled, so a laptop that takes work today still does.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `apply_to` | `"phones"`, `"battery"` | `"phones"` | `battery` also rules every other machine that reports a battery, laptops included. |
| `on_battery` | `"refuse"`, `"allow"` | `"refuse"` | Whether a machine that is not plugged in takes new tasks. |
| `min_battery_percent` | integer, 0 to 100 | `20` | Under this charge it takes none, plugged in or not, and again only from 5 points above it. |
| `max_temperature_celsius` | integer, 20 to 100 | `45` | From this battery temperature it takes none, and again only 3 degrees under it. A machine the system slows down for heat counts as hot. |

A phone that says nothing about its power takes no new task, with the
reason `power_unknown`.

### `[pool.upgrade]`

Which newer agent version the server asks the machines to run, and when
([ADR 43](../adr/0043-installers.md)). The version is the one the installers
install (`[pool.install] version`), so a `mode` other than `"off"` needs
`[pool.install] enabled = true`. It is named only after the release passed the
signature check, never an older one and never a pre-release. The server only
asks: a machine upgrades its agent if its owner allowed it there, with
[`paapeos-agent install --upgrades`](agent.md#upgrades), and no further than
that allows.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `mode` | `"off"`, `"patch"`, `"minor"`, `"any"` | `"off"` | How far from the version it runs an agent may be taken: patches of its minor version, anything of its major version, or any newer release. |
| `at_once` | integer, at least 1 | `1` | Most machines asked together. One that has not upgraded after 30 minutes gives up its place, and is asked again 20 hours after the first time; a machine removed from the pool gives it up at once. |
| `nights.start` | `HH:MM` (UTC) | `"02:00"` | From when a machine may be asked. |
| `nights.end` | `HH:MM` (UTC) | `"05:00"` | Until when. An end before the start crosses midnight; equal to it, the whole day. |

While the release cannot be read or checked, the server tries again 1, 5 and
15 minutes later and then once an hour, and logs each longer wait once. A
person who asks for an install script meanwhile is answered with a new try
after a minute.

### `[pool.profiles.<name>]`

Every task names a profile and gets only what it allows. A profile without
`commands`, `images` or `free_form` allows nothing to run.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `commands` | list of strings | `[]` | Programs a process task may run, compared exactly. A name without a path is looked up in the search path of the machine's agent, never the task's; such a task may not set `PATH`, `PATHEXT`, `ComSpec`, `GCONV_PATH` or a variable under `LD_` or `DYLD_`. An allowed program still does what its inputs say (a build runs the build scripts it is given), and may read other variables of its own. |
| `images` | list of strings | `[]` | Images a container task may use: exact references, or prefixes ending in `*`. |
| `vm_images` | list of strings | `[]` | Images a virtual machine task may start from, each by the digest of its file (`sha256:` and 64 hexadecimal digits). Any program may run inside. |
| `free_form` | boolean | `false` | Any command or image. Only for profiles kept to trusted callers. |
| `runners` | list of `"process"`, `"container"`, `"cluster"`, `"vm"` | all | Runners its tasks may use. |
| `max_cpu_millis`, `max_memory_bytes`, `max_disk_bytes` | integer | no limit | The most a task may ask for. |
| `max_gpus` | integer | `0` | The most GPUs a task may ask for. |
| `max_timeout_seconds` | integer | no limit | The longest time limit. |
| `machine_labels` | table | `{}` | Operator labels every machine that runs its tasks must have. Labels under `self.` are refused: machines announce those. |
| `allowed_labels` | list of strings | any | The label keys its tasks may require or prefer, besides its `machine_labels`. |
| `secrets` | list of strings | `[]` | Secrets its tasks may refer to, by name. |
| `isolation` | `"required"`, `"best_effort"` | the task's | `required` makes every task need its limits enforced by the runner. |
| `network` | boolean | allowed | `false` forbids its tasks the network: they run only on a runner that cuts it (containers and virtual machines), whatever their isolation, and wait with the reason `isolation` where there is none. |
| `phones` | `"never"`, `"allowed"`, `"only"` | `"never"` | Whether its tasks may run on phones. With `max_cpu_millis`, `max_memory_bytes` and `max_timeout_seconds`, a profile that says `allowed` gives phones only small tasks. |

### `[pool.kubernetes]`

The server runs container tasks itself as Kubernetes Jobs (ADR 9, "The
orchestrator is a means"): the cluster's nodes join the pool as machines of
origin `cluster` with the `cluster` runner, the scheduler still picks the
node, and each attempt is one Job pinned to it. Off by default; `enabled =
true` is refused unless `[pool] enabled = true`. The service account needs
the permissions in `deploy/kubernetes/pool-jobs.yaml`; see
[use Kubernetes nodes as machines](../how-to/use-kubernetes-nodes-as-machines.md).

| Key | Type | Default | Meaning |
|---|---|---|---|
| `enabled` | boolean | `false` | Whether the cluster's nodes join the pool and run attempts. |
| `namespace` | string | `"paapeos-tasks"` | Where the attempts' Jobs, pods and Secrets live. |
| `node_selector` | string | every node | A label selector of the nodes offered to the pool, as `kubectl get nodes -l` takes it. |
| `tolerations` | list of tables | `[]` | Tolerations of the attempts' pods: `key`, `operator` (`"Equal"` or `"Exists"`), `value`, `effect` (`"NoSchedule"`, `"PreferNoSchedule"`, `"NoExecute"`), `toleration_seconds` (with `NoExecute`). A node with a `NoSchedule` or `NoExecute` taint not tolerated here offers nothing, and neither does a cordoned one. |
| `secret` | string | none | The Secret, in `namespace`, that holds the values of the secrets tasks name, one key per secret. Without it, a task that names a secret is refused by this runner. |
| `pending_seconds` | integer | `600` | How long a Job may wait to run (an image to pull, a node that does not admit it) before it is stopped and its attempt ends as fenced (10 to 86400). |
| `gpu_resources` | list of strings | `["nvidia.com/gpu", "amd.com/gpu"]` | The extended resources that are GPUs. |
| `metrics` | boolean | `true` | Read the load of the nodes, and of the attempts' own pods, from the metrics API (`metrics.k8s.io`) when the cluster serves it; without it, what pods request counts alone. |
| `url` | string | in-cluster | The API server's URL. |
| `token_file` | path | the pod's service account token | The token to send. |
| `ca_file` | path | the pod's CA in the cluster, the system's with `url` | The API server's certificate authority. |

## `[app_platform]`

Installed apps ([ADR 13](../adr/0013-app-manifest.md), [ADR 14](../adr/0014-app-protocol.md)). Off by default: a server from before 0.10 behaves the same. Installing, updating, removing, enabling and disabling an app needs an operator's token and is audited.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `enabled` | boolean | `false` | Whether operators may install apps, and whether installed apps are asked, checked and shown. Off, installed apps keep their records and are contacted by nothing. |
| `allowed_hosts` | list of strings | `[]` | The only places paapeOS contacts for an app, as `host` or `host:port` (`192.0.2.40:8080`, `finance.example.com`), compared without case: an app served over HTTP, and the health check of a link app. Checked at install and on every call, so taking a host out stops its app at once. A name is resolved by paapeOS, which refuses one that resolves to loopback, link-local or multicast addresses; list names only from a DNS zone you trust, or list addresses. Empty refuses every app served over HTTP. |

How to: [install your first app](../tutorials/install-an-app.md), [build an app served over HTTP](../how-to/build-an-http-app.md).

## `[[sections]]`

Sections of the navigation besides the built-in ones ([ADR 16](../adr/0016-sections-as-data.md)). None by default. Apps are placed in a section by their manifest (`app.section`).

| Key | Type | Required | Meaning |
|---|---|---|---|
| `id` | string | yes | A lowercase letter, then lowercase letters, digits and `-`, 2 to 32 characters. Not the id of a built-in section (`overview`, `apps`, `media`, `code`, `agents`, `infra`, `pool`, `storage`, `network`, `monitoring`, `ml`, `vault`, `services`) nor a reserved one (`actions`, `admin`, `api`, `assets`, `healthz`, `lang`, `login`, `logout`, `mcp`, `refresh`, `sections`, `settings`, `theme`, `well-known`). |
| `names` | table | yes | `{ en = "...", es = "...", pt = "..." }`, each 1 to 60 characters. |
| `icon` | string | yes | A name of the interface's icon set (`apps`, `media`, `code`...); an unknown name is drawn as a neutral shape. |
| `order` | integer | yes | Sections are listed by order, then id. The built-in ones are 10, 20, 30... in the order above. |
| `audience` | string | no | Who sees it ([ADR 22](../adr/0022-credentials-and-audience.md)): `"member"`, `"viewer"` (when absent, as every built-in section) or `"operator"`. Who does not see a section sees none of the apps placed in it. A section for the household says `"member"`. |
| `shows` | string | no | A personal capability whose data the section shows first ([ADR 25](../adr/0025-personal-modules.md)): `finance`, `fitness`, `reading`, `news`. At most one section shows each. |
| `readers` | table | no | Only with `shows`, or on the household's shared sections `home`, `games` and `projects` ([ADR 31](../adr/0031-household-people.md), [ADR 37](../adr/0037-projects.md)): who, among the section's `audience`, may read what it shows. When present it replaces the default whole. |
| `readers.people` | list of strings | `[]` | Names of people who may read it: an API token's or a credential's `name`, or the name a person signs in with. At most 64. |
| `readers.roles` | list of strings | `[]` | `member`, `viewer` or `operator`: holders of that role or a higher one may read it. |
| `readers.agents` | boolean | `false` | Whether an agent may read it over MCP (`section_data`), with the token of someone it admits. The context for agents never carries it. |

A section that shows personal data is seen only by whom both its `audience` and its `readers` admit; to anyone else it is not found. Without `readers`, a section that shows a **sensitive** capability (`finance`, `fitness`) admits nobody: name who may read it. One that shows another personal capability is read by everyone its `audience` admits, people and agents. A sensitive section is never shown to a reader who did not sign in, even on an open server. See [set up personal sections](../how-to/set-up-personal-sections.md).

A declared section whose id is `home` shows the smart home before the apps placed in it, one whose id is `messages` the reader's own messages, one whose id is `games` the game libraries, the gaming computers ([ADR 50](../adr/0050-playing-games.md)) and the consoles behind a video converter ([ADR 61](../adr/0061-consoles-through-a-converter.md)), and one whose id is `study` the reader's own study decks ([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)). One whose id is `projects` shows the projects read from the code hosts ([ADR 37](../adr/0037-projects.md), [how to](../how-to/follow-your-projects.md)). A section with the id `updates` shows the updates of the lab. When `[updates]` is on and no section `updates` is declared, the server adds one; the same for `projects` when a code host lists repositories. Both are for viewers and operators and go last. It adds `files` too, for members as well and after the media, when a source of files is configured ([how to](../how-to/set-up-files.md#show-it)). `[interface]` can hide or move any of the three; a declared one always wins. An app cannot be placed in one of them while the server only adds it by itself, since it would lose its place the day `[updates]` is off, no code host lists repositories or no source of files is left: declare the section here first, and it takes apps as any other.

## `[events]`

The event log ([ADR 15](../adr/0015-event-bus.md)), kept in the `[state]` store.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `retention` | integer | `10000` | Events kept, from 100 to 1 000 000; the oldest are dropped beyond it. The audit log is separate and keeps everything. |
| `confirm` | integer | `2` | Samples in a row, from 1 to 10, that must show a change of a service's health, or of what needs attention, before it is told ([ADR 63](../adr/0063-what-is-told-without-being-looked-at.md)). They are `[state] sample_seconds` apart. |

## `[comms]`

The communications layer ([ADR 18](../adr/0018-communications.md), [reference](comms.md)). Off by default: without it paapeOS sends nothing and behaves as before. `paaped --check` builds every channel, reading its secret file and checking its target.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `enabled` | boolean | `false` | Whether paapeOS sends messages at all. |
| `dedup_seconds` | integer | `86400` | A message with the same recipient and `dedup_key` as one written this many seconds ago or less is not written again. |
| `outbox_days` | integer | `30` | Days the outbox keeps a message once every delivery of it has settled (delivered, merged into a digest, or dead), counted from its last change; `0` keeps everything, at most `3650`. A message with a delivery still pending, batched, sending or uncertain is never removed. Pruned hourly ([ADR 32](../adr/0032-outbox-and-section-buttons.md)). |

### `[comms.channels.<name>]`

One channel. `<name>` is 1 to 64 letters, digits and `- _ .`. Every table has `adapter`; the other keys depend on it. A credential is never written here: a key `password`, `token`, `secret`, `key` or `api_key` is refused, and the `*_file` keys name a file that holds it (one line, at most 4 KiB).

| Adapter | Key | Type | Default | Meaning |
|---|---|---|---|---|
| `smtp` | `host` | string | required | The mail server. |
| | `port` | integer | 587, 465 or 25 | By `tls`. |
| | `tls` | string | `"starttls"` | `starttls` (required, never skipped), `implicit` (TLS from the first byte) or `none` (only without credentials). |
| | `from` | string | required | The sender's address; its domain names the `Message-ID`s. |
| | `from_name` | string | none | The sender's name, one line, at most 100 characters. |
| | `username` | string | none | With `password_file`, authenticates (`AUTH PLAIN` or `LOGIN`). |
| | `password_file` | path | none | The password. |
| | `helo_name` | string | `from`'s domain | The name given in `EHLO`. |
| | `timeout_seconds` | integer | `30` | Each read; the whole conversation gets four times it. 1 to 600. |
| | `ca_file` | path | none | A certificate authority (PEM) to trust besides the public ones and `[http] extra_ca_files`. |
| `push` | `url` | string | required | The push server, `https` unless `allow_http`. |
| | `topic` | string | none | The topic for recipients without a `push_topic`. |
| | `token_file` | path | none | A bearer token. |
| | `timeout_seconds` | integer | `10` | 1 to 300. |
| | `allow_private` | boolean | `false` | Allow a private, loopback or link-local address. |
| | `allow_http` | boolean | `false` | Allow `http`. |
| | `ca_file` | path | none | As for `smtp`. |
| `webhook` | `url` | string | required | Where to `POST`, `https` unless `allow_http`. |
| | `secret_file` | path | required | The HMAC key, at least 16 characters. |
| | `timeout_seconds`, `allow_private`, `allow_http`, `ca_file` | | | As for `push`. |
| `centre` | | | | No options: the notification centre. |

### `[[comms.routes]]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `kinds` | list of strings | `[]` (every kind) | `alert`, `notice`, `transactional`, `digest`. |
| `min_priority` | string | `"low"` | The lowest priority it takes. |
| `channels` | list of strings | required | Channels of `[comms.channels]`. |
| `digest` | boolean | `false` | Collect into the next digest instead of sending at once. |

The routes can also be [changed from paapeOS](#settings-changed-here), and those saved
there replace the file's whole list. If the file then drops a channel that a
saved route names, the server still starts, but what was changed from paapeOS
no longer passes the checks: it runs on the file alone, with only the changes
to people and access kept, so the file's routes apply and every other saved
setting waits. The log and the settings screens say why. Put the channel back
in the file, or forget the changes with `paaped settings reset` (with the server
stopped).

### `[comms.users.<name>]`

| Key | Type | Meaning |
|---|---|---|
| `email` | string | Where e-mail for the user goes. |
| `push_topic` | string | The topic their phone listens to, 1 to 64 letters, digits, `-` and `_`. |

### `[comms.quiet_hours]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `start`, `end` | string | required | `HH:MM`; a window that ends before it starts runs over midnight. |
| `utc_offset_minutes` | integer | `0` | The clock they are read on, minutes east of UTC (−180 for UTC−3). |
| `bypass_priority` | string | `"urgent"` | The lowest priority sent anyway. Transactional messages are never held. |

### `[comms.rate_limit]`, `[comms.digest]`, `[comms.retry]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `rate_limit.per_recipient` | integer | `30` | Deliveries to one address on one channel per window; `0` for no limit. |
| `rate_limit.window_seconds` | integer | `3600` | The window. |
| `digest.every_seconds` | integer | `86400` | How often digests go, at least 60. |
| `digest.offset_seconds` | integer | `28800` | Seconds past each period's start (08:00 UTC). |
| `retry.attempts` | integer | `8` | Attempts in all, 1 to 100. |
| `retry.base_seconds` | integer | `30` | The wait after the first attempt. |
| `retry.max_seconds` | integer | `3600` | The longest wait. |

### `[[comms.events]]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `topics` | list of strings | required | `health`, `attention`, `actions`, `apps`, `tasks` or `app:<id>`. `paaped --check` warns about one that nothing here can publish. |
| `kind` | string | `"notice"` | The messages' kind. |
| `priority` | string | `"normal"` | Their priority. For `health` and `attention`, the loudest: degraded goes one step below, and what recovered is a `notice` of priority `low` ([table](comms.md#events-into-messages)). |
| `to` | list of strings | required | User names, or e-mail addresses (with `@`). An event about something with a rule of [`[access]`](#access) goes only to the users it is granted to, never to an address. |

How to: [send your first message](../tutorials/send-your-first-message.md), [set up e-mail, push and webhooks](../how-to/set-up-communications.md).

## `[updates]`

Updates ([ADR 34](../adr/0034-updates.md), [reference](updates.md)). Off by default. `enabled` alone is read-only and calls nothing outside the lab until a source of `[updates.sources]` is on; `apply` is the second switch. `paaped --check` builds every adapter, so a cluster, an engine or a forge that is not a service of the right adapter stops the start. Times are UTC.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `enabled` | boolean | `false` | Look at what is installed, newer and vulnerable. |
| `apply` | boolean | `false` | Change items. Needs `enabled`. |
| `scan_hours` | integer | `6` | Hours between two scans, 1 to 168. |
| `health_minutes` | integer | `10` | Minutes a changed item has to be healthy again, 1 to 120. |
| `settle_seconds` | integer | `120` | Seconds it must then stay healthy, with no container of the new version restarting, 0 to 3600. |
| `notify` | list of strings | `[]` | Users of `[comms]` who get the monthly summary and the alerts. |
| `self_image` | string | none | The image paapeOS is published as, to tell a newer server version. |
| `index_hours` | integer | `12` | Hours between two looks at the indexes of apps and programs, at least 1. |
| `keep_clients` | boolean | `true` | Keep the project's Android client, at the server's own version, for devices to download from `/get` ([how to](../how-to/offer-programs-to-devices.md)). It needs `[state] path`, and works while `enabled` is `false`. The files come from the release source (`[pool.install] releases` and `repository`), at start and every `index_hours`, and are kept only when the release's signed sums list them. |

### `[updates.sources]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `registries` | boolean | `false` | Ask images' registries for tags and digests (anonymous pull tokens). |
| `image_contents` | boolean | `false` | Download images' layers to read their packages and libraries. |
| `osv` | boolean | `false` | Send package names and versions to OSV.dev for advisories. |
| `kev` | boolean | `false` | Download CISA's catalogue of known exploited vulnerabilities, once a day. |
| `epss` | boolean | `false` | Send CVE ids to FIRST's EPSS for their exploit prediction. |
| `index` | boolean | `false` | Read the project's [index of apps and programs](update-index.md), from the release source (`[pool.install] releases` and `repository`). |
| `osv_url`, `kev_url`, `epss_url` | string | the public services | Another address (a mirror). |

### `[[updates.indexes]]`

An [index of apps and programs](update-index.md) that somebody else publishes. Nothing signs it: what it lists is trusted only for its address and the SHA-256 of each file.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `id` | slug | required | The id the index's file says, unique, never `paapeos` nor `hand`. |
| `address` | string | required | Where the file is: `https://`, or `http://` to this computer, with no credentials. |

### `[updates.window]` and `[updates.nights]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `window.week` | integer | `1` | Which one in the month, 1 to 4, or 5 for the last. |
| `window.weekday` | string | `"sun"` | `mon` to `sun`. |
| `window.start` | string | `"03:00"` | `HH:MM`. |
| `window.hours` | integer | `3` | 1 to 24. |
| `nights.start`, `nights.end` | string | `"02:00"`, `"05:00"` | The quiet nights, for urgent fixes; may cross midnight. |

An operator may choose both on the updates screen; that choice is kept in the state store and wins.

### `[[updates.rules]]`

The first rule whose `pattern` (an item reference, `*` for any run of characters) matches an item applies; a person's choice on the screen wins over it.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `pattern` | string | required | Such as `image:cluster/db/*`. |
| `track` | string | `"patch"` | `digest`, `patch`, `minor`, `major` or `none`. |
| `auto` | boolean | as the policy decides | `false`: only a person updates it. `true`: also majors and databases. |
| `without_snapshot` | boolean | `false` | A stateful item may be updated with no snapshot. |
| `database` | boolean | as the adapter says | Treat it as a database (never automatic). |

### `[[updates.clusters]]`

A cluster whose workloads may be changed. Needs the opt-in manifest `deploy/kubernetes/updates.yaml`.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `service` | string | required | A `[[services]]` id of adapter `kubernetes`. |
| `namespaces` | list of strings | required | The only namespaces changed. |
| `token_file` | path | the service's | The updater's own token. |
| `snapshots` | boolean | `true` | Before a workload that keeps data is updated, take a `VolumeSnapshot` of each of its claims, and update only once all are ready ([how](updates.md#snapshots-before-an-update)). |
| `snapshot_class` | string | the cluster's default | The `VolumeSnapshotClass` of those snapshots. |

### `[[updates.compose]]`

A Docker Compose project whose files this server may change, and whose services it may bring up again. Used only with `apply = true`. The server needs the `docker` command with its Compose plugin (2.30 or later), and the files at the path the project was brought up from ([how](../how-to/keep-the-lab-patched.md#docker-compose), [what it does](updates.md#services-of-a-compose-project)).

| Key | Type | Default | Meaning |
|---|---|---|---|
| `service` | string | required | A `[[services]]` id of adapter `docker`: the engine the project runs on. |
| `project` | string | required | The project's name, as `docker compose ls` shows it. |
| `files` | list of paths | required | Every file it is brought up with, in that order, by absolute path. |
| `engine` | string | the service's `url` | The engine the `docker` command is given, written as `DOCKER_HOST` is (`unix:///var/run/docker.sock`). Needed when the service's address is read-only, `https://` or asks for a token. |

### `[[updates.managed]]`

Items declared in a git repository: a change is proposed there as a branch and a pull request, never made in the cluster.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `pattern` | string | required | Which items. |
| `forge` | string | required | A `[[services]]` id of adapter `forgejo` (its `token_file` writes). |
| `repository` | string | required | `owner/name`. |
| `path` | string | required | The file that holds the image reference. |
| `branch` | string | `"main"` | The branch proposed to. |

### `[[updates.registries]]` and `[updates.limits]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `registries.host` | string | required | A registry, as image references name it (`registry.example.org:5000`). |
| `registries.token_file` | path | none | `user:password` (basic) or a token (bearer). |
| `registries.allow_http` | boolean | `false` | Plain HTTP, for a registry on the lab's own network. |
| `limits.layer_mib` | integer | `512` | The largest layer read. |
| `limits.image_mib` | integer | `2048` | The largest image read. |
| `limits.file_mib` | integer | `512` | The largest file of an index downloaded. |

## `[studio]`

The Studio ([ADR 29](../adr/0029-studio.md)): what it offers beyond the services it reads. Empty by default; each part then says it is not configured. A declared section whose id is `studio` shows it.

### `[[studio.images.workflows]]`

A workflow people may run on an image generator (a `comfyui` service). Each file is read and checked when the server starts and by `paaped --check`.

| Key | Required | Meaning |
|---|---|---|
| `id` | yes | A lowercase letter, then lowercase letters, digits and `-`, at most 32; unique. |
| `name` | yes | What people read, 1 to 120 characters. |
| `service` | when there are several generators | The `[[services]]` id of the generator it runs on. |
| `file` | yes | The workflow in the generator's own format, a JSON object of at most 1 MiB (for ComfyUI: Export (API)). |
| `slots.prompt` | yes | A JSON pointer (RFC 6901) to where the prompt goes, such as `/6/inputs/text`. |
| `slots.negative`, `slots.seed`, `slots.width`, `slots.height`, `slots.steps`, `slots.model` | no | Where each of those goes. A parameter the workflow has no slot for is refused. Each pointer must point at a value already in the file. |

Every value is checked before it is written: a prompt of at most 2000 characters without control characters, a seed up to 2^53−1, sides from 64 to 4096 pixels in multiples of 8, 1 to 200 steps, and a model only by a name the generator lists. paapeOS adds no content filter: what the generator makes is the operator's policy.

### `[studio.videos]` and `[[studio.videos.presets]]`

Video jobs: transcode, cut and thumbnail, each a task of the [machine pool](#pool) placed by the scheduler, never pinned to a machine. Arguments are built from the preset's typed values only (FFmpeg 9.1), never from a command line.

| Key | Meaning |
|---|---|
| `image` | The container image with FFmpeg, as `[pool.profiles.<profile>] images` allows it, such as `docker.io/jrottenberg/ffmpeg:9.1-ubuntu2404` (its entry point is `ffmpeg`). |
| `program` | The program to run in the image when its entry point is not `ffmpeg`. |
| `profile` | The `[pool.profiles.<name>]` jobs run under; it must exist (checked at start). Let it accept only the agent's runners (`runners = ["container"]`): the cluster runner neither fetches the source nor keeps the result. |

A preset:

| Key | Default | Meaning |
|---|---|---|
| `id`, `name` | | A lowercase id (letters, digits, `-`); what people read. |
| `kind` | | `transcode`, `cut` (`start_ms` and `end_ms`) or `thumbnail` (`at_ms`). |
| `video` | | `h264`, `h265`, `av1` (SVT-AV1), `vp9`, `h264_nvenc`, `hevc_nvenc` (need `gpus = 1`) or `copy`. Not for a thumbnail. |
| `quality` | the encoder's | The constant rate factor: 0 to 51 (H.264, H.265, NVENC), 0 to 63 (AV1, VP9); for a thumbnail, the JPEG quality, 2 (best) to 31. |
| `speed` | `medium` | `fastest`, `fast`, `medium`, `slow`, `slowest`, mapped to each encoder's own presets. |
| `max_height` | | The tallest result, keeping the aspect ratio (`scale=-2:'min(H,ih)'`); an even number. Not with `copy`. |
| `audio` | | `aac`, `opus`, `copy` or `none`. Not for a thumbnail. |
| `audio_kbps` | `128` | 32 to 512, for `aac` and `opus`. |
| `container` | | `mp4` (with `+faststart`), `mkv` or `webm` (VP9 or AV1, Opus or no audio). Not for a thumbnail. |
| `cpu_millis`, `memory_mb`, `disk_mb`, `gpus`, `timeout_minutes` | `2000`, `2048`, `10240`, `0`, `120` | What the task asks the scheduler for. |

A job's source is a bundle of the pool (a tar archive by its SHA-256, which the agent finds in its bundle directory or a shared mount, or downloads from the server) and a file in it; the file is unpacked under `/work/in` and the result written to `/work/out`, kept as the task's artifact.

### `[studio.games]`, `[[studio.games.engines]]` and `[[studio.games.projects]]`

Game projects and their builds, each a task of the [machine pool](#pool). **Engines are data**: another engine needs configuration, not code.

| Key | Meaning |
|---|---|
| `[studio.games] profile` | The `[pool.profiles.<name>]` builds run under; it must exist (checked at start) and allow each engine's image. Let it accept only the agent's runners: the cluster runner fetches no commit and keeps no build. |

An engine:

| Key | Default | Meaning |
|---|---|---|
| `id`, `name` | | A lowercase id; what people read. |
| `image` | | The container image, such as `docker.io/barichello/godot-ci:4.8`. |
| `program` | the image's entry point | The program in it, such as `godot`. |
| `args` | | The arguments. Each is fixed text in which only `{project}` (`/work/project`, or the project's `path` in it), `{preset}` (the export's preset) and `{output}` (`/work/out/<file>`) are replaced; any other `{` or `}` is refused, and `{output}` is required. Godot 4.8: `["--headless", "--path", "{project}", "--export-release", "{preset}", "{output}"]`; its export templates must be in the image. |
| `cpu_millis`, `memory_mb`, `disk_mb`, `timeout_minutes` | `2000`, `4096`, `10240`, `60` | What a build asks the scheduler for. |

A project:

| Key | Meaning |
|---|---|
| `id`, `name` | A lowercase id; what people read. |
| `engine` | An engine's id. |
| `repository` | Its git address, over `https`, `http`, `ssh` or `git`; the agent fetches the commit a build names, by its full id. |
| `path` | The directory of the repository that holds the project, when it is not the root. |
| `exports` | 1 to 16 `{ preset, file }`: the engine's name for the export (Godot: a preset of `export_presets.cfg`: letters, digits, spaces, `. _ - ( )`) and the file the build writes, kept as its artifact. |

## `[[services]]`

One block per service. See [add a service](../how-to/add-a-service.md).

| Key | Type | Required | Meaning |
|---|---|---|---|
| `id` | string | yes | Short and unique: lowercase letters, digits and hyphens. Names the service in the API and in the health history. |
| `adapter` | string | yes | The kind of service (`paaped --adapters` lists them): `prometheus`, `alertmanager`, `gatus`, `uptime-kuma`, `node-list`, `kubernetes`, `proxmox`, `libvirt`, `truenas`, `vaultwarden`, `openai`, `hf-hub`, `hangar`, `forgejo`, `oci`, `nuget`, `plex`, `jellyfin`, `sonarr`, `radarr`, `qbittorrent`, `seerr`, `prowlarr`, `bazarr`, `speedtest-tracker`, `adguard-home`, `pihole`, `headscale`, `wg-easy`, `tailscale`, `opnsense`, `cert-manager`, `certificate-files`, `acme`, `traefik`, `caddy`, `cloudflared`, `frp`, `sunshine`, `gbs-control`, `newpipe`, `web`. |
| `name` | string | no | What people see; the id when not given. |
| `url` | string | per adapter | Where it answers. Required by most adapters; `kubernetes` and `hf-hub` have a default, and `libvirt` reads this machine without one. In an adapter whose address is an API or metrics endpoint and not a page for people, the icon opens the service's page in paapeOS and this address is asked only to check health. |
| `token_file` | path | per adapter | File with the token or key, read on every request. Refused on adapters that send no token (`node-list`, `cloudflared`, `libvirt`, `vaultwarden`, `gbs-control`, `newpipe`, `web`); required by `plex`, `jellyfin`, `sonarr`, `radarr`, `seerr`, `prowlarr`, `bazarr`, `speedtest-tracker` and the others whose table in the [adapter reference](adapters.md) says so. |
| `runs_on` | string | no | Where it runs, in your own words; shown on the service map. The machine is [found by itself](../explanation/visual-shell.md#where-a-service-runs): when this names another one, Settings > Services says so. |
| `category` | string | no | When set, the service is also a tile on the Apps screen, in this group, if its `url` is a page to open (`http://` or `https://`); a source of files never is. |
| `place` | string | no | Where the service stands in the launcher and on the home screen ([ADR 92](../adr/0092-one-place-each.md)): `everyday`, `system`, `tools` (the folder of the programs behind the apps) or `hidden` (nowhere in the shell). When not given, its kind says it: a source of files stands inside the files, a service that only reports certificates in Settings, Certificates, any other service among the tools. At the host of an installed app's entry in [`[forward_auth.apps]`](#forward_auth) it says where that app stands. |
| `health_path` | string | no | Path (starting with `/`) asked to learn whether it answers; `url` itself when not given. |
| `options` | table | no | `[services.options]`: settings only that adapter understands. An unknown option is an error. |

Options by adapter (details in [the adapter reference](adapters.md)):

| Adapter | Option | Type | Default | Meaning |
|---|---|---|---|---|
| `truenas` | `username` | string | required | The user the API key in `token_file` belongs to. |
| `truenas` | `ca_file` | path | none | CA of the certificate of the NAS. |
| `alertmanager` | `filter` | list of strings | `[]` | Matchers passed to the API, e.g. `['severity=~"warning\|critical"']`. |
| `alertmanager` | `ignore` | list of strings | `["Watchdog", "InfoInhibitor"]` | Alert names never shown. `[]` shows everything. |
| `uptime-kuma` | `username` | string | empty | Only while no API key was ever made there: the login's user; `token_file` holds its password. |
| `node-list` | `nodes` | list of strings | none (required) | The machines, from 1 to 64, each `name=address`: `http://` or `https://` for a `node_exporter`, `tcp://host:port` for a port that only has to answer. |
| `kubernetes` | `ca_file` | path | in-cluster CA | Certificate authority of the API server. |
| `kubernetes` | `discover_ingresses` | boolean | `true` | List Ingress hosts as apps. |
| `kubernetes` | `endpoints` | boolean | `false` | Read where a service without a selector sends (`endpointslices`), to say on which machine it is. The shipped role does not grant it. |
| `kubernetes` | `longhorn` | boolean | `false` | Read Longhorn volumes for the Storage screen. |
| `proxmox` | `ca_file` | path | none | The certificate authority of the cluster (PEM), trusted besides the public ones. |
| `proxmox` | `machines` | boolean | `true` | List the nodes as machines too; `false` when another source already does. |
| `libvirt` | `uri` | string | `qemu:///system` | The connection to open on that machine, as `driver:///path`. |
| `libvirt` | `socket` | path | `/run/libvirt/libvirt-sock-ro` | The read-only socket of this machine; not with `url`. |
| `libvirt` | `cert_file`, `key_file` | path | none (required with `url`) | The client certificate and its key. |
| `libvirt` | `ca_file` | path | none | Certificate authority of the server at `url`. |
| `traefik` | `addresses` | list of strings | the IP in `url` | The addresses the proxy answers on, each an IP with or without a port. |
| `traefik` | `sees_clients` | boolean | not known | Whether it sees each client's own address. Only `true` lets a reach be applied. |
| `traefik` | `dynamic_dir` | absolute path | none | A directory its file provider watches, where a reach is applied. Without it paapeOS only reads. |
| `traefik` | `username` | string | none | Sign in to the API with this user (HTTP Basic); `token_file` holds the password. |
| `caddy` | `addresses` | list of strings | the IP in `url` | The addresses the proxy answers on, each an IP with or without a port. |
| `caddy` | `sees_clients` | boolean | not known | Whether it sees each client's own address. Only `true` lets a reach be applied. |
| `caddy` | `username` | string | none | Sign in to what is in front of the admin API with this user (HTTP Basic); `token_file` holds the password. |
| `cloudflared` | `machine` | IP address | the IP in `url` | The machine the daemon runs on: what its `localhost` means. |
| `frp` | `username` | string | none | The user of the client's web server (HTTP Basic); `token_file` holds the password. |
| `frp` | `machine` | IP address | the IP in `url` | The machine the client runs on: what its `127.0.0.1` means. |
| `hf-hub` | `author` | string | none | Only this user's or organization's models. Required without `url`. |
| `jellyfin` | `user` | string | the server's only enabled user | Whose catalogue is shown, by name or id: what was watched, the point reached and what comes next. Needed when the server has several users. |
| `jellyfin` | `player_apps` | string | [the known ones](adapters.md#jellyfin) | The application to open on a kind of device, as `"tizen=<id>,android-tv=<id>"`; replaces the default of each platform it names. |
| `plex` | `player_url` | URL | the service's `url` | Where televisions and other players reach the media server: scheme, host and port, no path. |
| `plex` | `player_apps` | string | [the known ones](adapters.md#plex) | The application to open on a kind of device, as `"tizen=<id>,android-tv=<id>"`; replaces the default of each platform it names. |
| `qbittorrent` | `username` | string | none | Log in with this user; `token_file` holds the password. |
| `acme` | `names` | list of strings | none (required) | The names of the certificate; `*.home.example.org` is a wildcard. |
| `acme` | `agree_terms` | boolean | none (required) | `true` once you read the authority's terms of service. |
| `acme` | `state_dir` | absolute path | none (required) | An existing directory for the key, the chain and the account, writable by the server. |
| `acme` | `resolver` | `address[:port]` | none (required) | Asked whether the record can be seen before the authority looks. |
| `acme` | `dns` | `rfc2136`, `cloudflare` or `acme-dns` | none (required) | Who writes the DNS record; `token_file` holds its secret. |
| `acme` | `directory` | `https` address | Let's Encrypt's staging directory | The authority's ACME directory. |
| `acme` | `contact` | string | none | An e-mail address for the authority. |
| `acme` | `server`, `zone`, `key_name`, `algorithm` | string | none (required); `hmac-sha256` for `algorithm` | With `dns = "rfc2136"`: the DNS server, the zone and the TSIG key. |
| `acme` | `username`, `subdomain` | string | none (required) | With `dns = "acme-dns"`: the account there; `url` is its server. |
| `sunshine` | `mac` | string | none | The computer's hardware address, `aa:bb:cc:dd:ee:ff`; without it the computer cannot be woken. |
| `sunshine` | `broadcast` | string | `255.255.255.255:9` | Where the magic packet goes: an IPv4 address, with or without a port. It does not leave a container or pod network ([adapter](adapters.md#sunshine)). |
| `sunshine` | `apps` | list of strings or `{ name, game }` | `[]` | The apps to offer, named as in Sunshine; they are declared, not read. `game` is the name that joins it to the same game on another computer, or `false` when it is no game ([adapter](adapters.md#sunshine)). |
| `sunshine` | `wake_seconds` | integer | `180` | How long a wake-up is waited for, from 1 to 900. |
| `sunshine` | `username` | string | none | The user of Sunshine's web page, whose password `token_file` holds: with both, what the computer streams can be ended from paapeOS. |
| `sunshine` | `certificate_file` | path | none | The certificate that page presents (PEM): it alone is accepted. |
| `sunshine` | `admin_url` | address | `https`, one port after `url` | Where that page answers. |
| `gbs-control` | `consoles` | list of tables | none (required) | The consoles connected to the converter, each `{ name, slot, input }`: the name people read, the converter's slot saved for it (one character, as its page shows it) and the television's input the converter is on. |
| `gbs-control` | `socket_port` | integer | `81` | The port of the converter's web socket, only when something forwards it elsewhere. |
| `folder` | `path` | absolute path | none (required) | The folder that is the source's root; read only, never left by `..` or a link. |
| `folder`, `smb` | `person` | string | none | Whose folder it is: only that person reads it (ADR 36). Exactly one of `person` and `readers`. |
| `folder`, `smb` | `readers` | list of strings | none | The people a shared folder is shared with; at least one. |
| `smb` | `user` | string | none (required) | The account it signs in with; never empty, never `guest`. `token_file` holds its password. |
| `smb` | `domain` | string | `""` | The account's domain; empty for a local account. |
| `smb` | `encryption` | `offered` or `required` | `offered` | `offered` encrypts whenever the server offers a cipher; `required` refuses a server that offers none. |

The capabilities `machines`, `alerts`, `checks`, `cluster`, `volumes` and
`vault` take one service each; `models`, `code`, `media`, `downloads`,
`wanted` and `requests` take any number.

A source of files (`folder`, `smb`) is one person's (`options.person`) or
shared with the people `options.readers` names ([ADR 36](../adr/0036-files.md)):
nobody else reads it, operators included. A service `url` of `smb` starts
with `smb://` and one of `libvirt` with `tls://` (every other adapter's with
`http://` or `https://`).

An account that belongs to one person (an inbox: `matrix`; a photo
library: `immich`) names that person in `options.person`: the name they
sign in to paapeOS with. That is the only link between a person and an
account of the product behind a section ([ADR 31](../adr/0031-household-people.md));
nothing is matched by a user name or an e-mail address the product knows.
A person with no account linked is told the section is not set up for
them, and is never shown somebody else's.

## `[[apps]]`

Web apps that are not discovered from Ingress hosts.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Its name. |
| `url` | string | yes | Where it answers. |
| `category` | string | no (`"apps"`) | The group it is shown in. |
| `place` | string | no (`"tools"`) | Where the link stands in the launcher, as `place` of a [service](#services). An address found by a cluster is moved by declaring it here. At the host of an installed app's entry in [`[forward_auth.apps]`](#forward_auth) it says where that app stands, and the app's icon opens this address. |

## `[[agents]]`

Long-running AI agents. Each is up when its workload has every replica ready
and, when a `url` is given, the URL answers.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Its name. |
| `role` | string | no | What it is for, in your words. |
| `url` | string | no | Where it answers for the health check. It is never opened as a page: the card leads to the workload's detail in paapeOS. |
| `workload` | string | no | `namespace/name` of the cluster workload that runs it; needs a `kubernetes` service. |

## `[[inventory]]`

The machines and devices, as you know them. Served as written at
`GET /api/v1/inventory`, in the MCP tool `inventory` and in the context for
agents. **Readable by anyone in open mode: never put a secret here.**

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Its name. |
| `address` | string | no | Its network address. |
| `role` | string | no | What it is for: "cluster node", "storage", "router"... |
| `os` | string | no | Its operating system. |
| `hardware` | string | no | Processor, memory, disks. |
| `access` | string | no | How it is reached ("ssh by key", "web interface only"). |
| `runs` | list of strings | no | What runs on it. |
| `notes` | string | no | Anything else worth knowing. |

## `[[topology.links]]`

Open **Network → Map**. It draws the machines, how each is joined and what runs
on it ([what it reads](../explanation/visual-shell.md#the-network)). The whole graph is on the page
`/infra/topology`, under the map. The server builds it on
request from configured sources. Inventory and links are optional.
The five views show physical connections, logical networks, compute,
applications and storage. Select a device to see its immediate neighbours.
Each numbered connection has a row with its source and any reported ports.

| Source | What it contributes |
|---|---|
| Pool agent | OS, architecture, CPU count, RAM, reported GPUs, connectivity and the latest interface addresses and prefixes. Update the agent to include [interfaces](pool-api.md#post-apiv1poolheartbeat). |
| Machine and storage providers | Machine state, disks, pools, filesystems, persistent volumes and claims. |
| Docker | Engine host, containers, network membership, named volume mounts and Compose services and dependencies when labelled. Requires read access to `/info` and `/containers/json`. |
| Kubernetes | Nodes, workloads, pod placement, volume claims and ingress backends. Allow listing pods, services, ingresses and ReplicaSets. Without ReplicaSet permission the immediate controller is shown. Service selectors match labels in the same namespace. |
| Network providers | Unexpired DHCP leases, local DNS address records and results of the configured DNS comparison. The map does not read DNS query history. |
| Apps and registered services | Endpoint hosts and explicit `runs_on` locations. A URL describes an endpoint. It does not prove where a process runs: that is [followed apart](../explanation/visual-shell.md#where-a-service-runs), through the clusters and the proxies, for the map and the services. |
| Prometheus | Interfaces, LLDP neighbours, port VLANs, active system services, virtual machines, containers and datastores when exported. See below. |

The Prometheus adapter reads `node_uname_info`, `node_network_up` and
active `node_systemd_unit_state` services. For SNMP and LLDP it reads
`ifOperStatus`, `dot1qPvid`, `lldpRemSysName` and `lldpRemPortId`.
For Proxmox it reads `pve_guest_info`, `pve_up` and `pve_storage_info`.
For libvirt it reads `libvirt_domain_info_state`. These metrics require
compatible exporters and labels. The map never opens SNMP or hypervisor
sessions or scans address ranges. Normal configured provider reads,
DNS checks and app health checks still run.

Use unique machine names across the installation. Exact machine names,
normalized DNS names, IP addresses and subnet prefixes are shared across
sources. Overlapping address spaces can therefore share a vertex.
Other resources have source and scope in their identifiers. A failed
source leaves other observations visible. Health stays unknown without
a measurement. If observations disagree the worst known state wins.
Topology readers can see internal names, addresses and relationships.
Restrict access to Infra and treat exported diagrams as internal data.

### Adding manual connections

To try the [example](../../examples/topology.toml), run
`paaped -c examples/topology.toml` and visit
`http://127.0.0.1:18739/infra/topology`. For your installation, add links
to the file that already holds the inventory, check it with `paaped --check -c config.toml`
and restart the server.

```toml
[[inventory]]
name = "switch"

[[inventory]]
name = "storage"
address = "192.0.2.20"
role = "NAS"
runs = ["Backups"]

[[topology.links]]
from = "switch"
from_port = "SFP1"
to = "storage"
to_port = "eth0"
label = "10 GbE · VLAN 20"
```

Only `from` and `to` are required. Both are exact, case-sensitive inventory
names. When links are present, names must be unique and non-empty. The
server rejects unknown endpoints, self-links and repeated links (including
the reverse). Separate ports, labels or layers distinguish parallel connections.
The optional `layer` defaults to `physical`. Other values are `logical`,
`compute`, `applications` and `storage`. The server reserves `source` for
observations. The first declared `from` in each connected group starts its
layout. A manual link and a matching observation can coexist.

The diagram and its download follow Infra read access. Anyone who can
reach an open server can see them. Review addresses and service names
before sharing the SVG. The graph omits inventory access instructions,
notes and service URLs.

## `[network]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `names` | list of strings | `[]` | Names to resolve besides the hosts of the apps and the ingress routes. |
| `check_app_hosts` | boolean | `true` | Resolve the host of every app on every DNS server. |
| `remote_access` | boolean | `false` | Whether operators may let new devices in through a way in from outside (`headscale`, `wg-easy`; `tailscale` is read only and never lets one in). A new device can reach the lab from outside, so every enrolment is refused until this is `true`. Taking a device out is always allowed. A device's key is shown once and never stored, logged or audited ([ADR 28](../adr/0028-network-services.md)). |
| `query_log` | boolean | `false` | Whether operators may read what each device asked a DNS filter for (`GET /api/v1/network/filters/{id}/queries`, `paapeos net queries`). It shows what people browse: off by default, and even when on it never reaches `/context.md`, the MCP tools, the server's log or the audit log ([ADR 28](../adr/0028-network-services.md)). |
| `measure` | boolean | `true` | Whether the network measures itself for the map ([how](../how-to/measure-the-network.md), [ADR 94](../adr/0094-the-network-measures-itself.md)): the machines of the pool on the server's own network, and the server when it stands on it, time small echoes to the devices there, one machine at a time and under 100 packets a second. `false` sends nothing and erases what was measured. |
| `measure_networks` | list of strings | `[]` | Networks to measure besides the server's own, such as `["198.51.100.0/24"]`: those of machines of the pool elsewhere. |
| `resolvers` | list of tables | `[]` | The DNS servers, as `[[network.resolvers]]`. Without any, the DNS comparison is not configured. |

### `[[network.resolvers]]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Its name, as shown. |
| `address` | string | yes | IP address, optionally with a port (`10.0.0.53`, `10.0.0.53:5353`, `[2001:db8::1]:53`); port 53 by default. Host names are refused. |

## `[networking]`

Targets the Networking screen (`/networking`, `/api/v1/networking`, MCP `networking`) probes itself, without an external service ([ADR 45](../adr/0045-networking.md)). Empty by default; without entries the screen says it is not configured.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `ports` | list of tables | `[]` | TCP ports to check, as `[[networking.ports]]`. |
| `health` | list of tables | `[]` | Network health checks, as `[[networking.health]]`. |

### `[[networking.ports]]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Its name, as shown; unique in the list; 1 to 120 characters. |
| `host` | string | yes | Host name or address; no scheme, path or spaces. |
| `port` | integer | yes | TCP port, 1 to 65535. |

A probe opens a TCP connection with a 3-second limit and reports open or closed, latency in milliseconds and a short reason when it fails.

### `[[networking.health]]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Its name, as shown; unique in the list. |
| `url` | string | one of the two forms | `http://` or `https://` address without user credentials, a fragment, control characters or backslashes. Sends an HTTP GET with a 5-second limit; a response below 500 is up. The displayed address omits its query. |
| `host` | string | one of the two forms | Host name or address for a TCP connection; needs `port`. |
| `port` | integer | one of the two forms | TCP port for `host`, 1 to 65535. |

Each entry has either `url`, or `host` and `port`; giving both or neither is refused by `--check`.

### `[networking.speedtest]`

paapeOS's own scheduled speed test, run in the background one run at a time. Off by default, so paapeOS makes no outbound call for it unless `enabled = true`. A run requests a byte range and reads at most `download_bytes` from `download_url`, then uploads `upload_bytes` to `upload_url` with POST; the time limit applies to each phase. Its ping measures the time to the HTTP response headers. HTTP checks and speed tests follow redirects only on the same origin. Results are kept newest first in the state store, bounded by `retention`. They survive restart when `[state] path` is set; otherwise the history lasts the server run. Missed cycles while the server was down are skipped. An unreadable or invalid history prevents new runs, and its error is exposed in `status.history_error` with no next run time. Requests to run a second test while one is queued or running are refused and audited.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `enabled` | boolean | `false` | Whether the test is scheduled and operators may run it from the screen or action `networking_speedtest`. |
| `interval_minutes` | integer | `60` | Minutes between runs, 1 to 10080. The next run is counted from when the last run finished. |
| `download_url` | string | none | HTTP(S) address whose GET returns a body; required when enabled. The same URL restrictions as health checks apply. |
| `upload_url` | string | none | HTTP(S) address that accepts a POST body; required when enabled. The same URL restrictions as health checks apply. |
| `download_bytes` | integer | `25000000` | Bytes read at most before stopping the download, 10000 to 50000000. |
| `upload_bytes` | integer | `10000000` | Bytes sent in the upload, 10000 to 50000000. |
| `timeout_seconds` | integer | `60` | Time limit for each phase, 5 to 600. |
| `retention` | integer | `100` | Results kept in the history, 1 to 1000. |

## `[exposure]`

Certificates the house trusts, and who may reach each service ([ADR 33](../adr/0033-certificates-and-reach.md)). Every service is `house` unless an operator declares otherwise from paapeOS; declarations are kept in the `[state]` store, not here.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `house_domains` | list of strings | `[]` | The house's domains (`home.example.org`): names under them are the house's. What an internal authority's name constraints are judged against. |
| `house_networks` | list of networks | `[]` | The house's networks (`192.0.2.0/24`). Inside them is the house; applying `house` lets only them in. Without any, no reach is applied. |
| `vpn_networks` | list of networks | `[]` | The addresses the house's VPN gives devices (`100.64.0.0/10`), also let in for a service declared `vpn`. |
| `allow_namespaces` | list of strings | `[]` | Namespaces let in to a service's pods, besides the ingress controller's and the service's own, when a reach is applied (a metrics scraper, a tunnel's connector). |
| `apply` | boolean | `false` | Whether operators may apply a reach: write a cluster's network policy and an ingress's allow-list, or a file or a handler for a proxy outside a cluster (`traefik`, `caddy`). Off by default; every apply is shown first, checked afterwards and undone by itself when something stops answering. Needs `[server] public_url`. |
| `probe` | boolean | `true` | Whether each service's page is asked once, without credentials, to see whether it asks for sign-in, is an administration page, or asks for a password over plain `http`. |
| `profile_certificate` | path | none | A PEM file with the certificate that signs the profile for iPhone, iPad and Mac (`/trust/house.mobileconfig`) and its chain after it ([how to](../how-to/trust-the-house.md#sign-the-profile-for-iphone-ipad-and-mac)). Without it the profile is served unsigned. Refused: an authority's own certificate, one out of date, a file that holds a private key. |
| `profile_key` | path | none | The PEM file of its private key: RSA, or ECDSA P-256 or P-384. Goes with `profile_certificate`: one without the other does not start. Read for each signature, so a renewed certificate needs no restart; its content never appears in logs, errors or answers. |

## `[context]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `notes_file` | path | none | A Markdown file put first in the context for agents: house rules, how access works, known limits. Read on every request. Readable by anyone in open mode. |

## `[interface]`

What every interface starts from ([ADR 30](../adr/0030-settings.md)). A
person's own language and theme still win for them.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `theme` | string | `"cyberpunk"` | The default theme of every page, signed in or not: a built-in theme of the shell (`cyberpunk`, `light`, `dark`, ...), or `auto` (light or dark, as the reader's device says). Before the sign-in it is the only one used (ADR 86). |
| `sections.<id>.order` | integer | the section's | Its place in the navigation, instead of its declared `order` (0 to 100000). |
| `sections.<id>.hidden` | boolean | `false` | Left out of the navigation and the shell's home; its address still answers, to whom it is shown. `overview` cannot be hidden. |

`<id>` is a built-in section's id or one of `[[sections]]`.

## `[settings]`

What may be changed from paapeOS itself ([ADR 30](../adr/0030-settings.md)).
Only in this file: nothing changed from paapeOS can change it.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `enabled` | boolean | `true` | Whether the settings changed from paapeOS are read and new changes taken. Off, the server runs on the file with roster changes applied and the settings screens only read. |
| `files_dir` | path | none | An absolute directory: a `token_file` or a `*_file` option set from paapeOS may name a file inside it. Unset, only the reference this file already gives the same service may be given again. |
| `agents` | list of strings | `[]` | Names of agents' and apps' credentials that may change settings. Without it they read them only. What a rule of [`[access]`](#access) hides from one is not there for it to change. |

## `[people]`

The people of the house ([ADR 44](../adr/0044-people-in-settings.md)).
Every holder of an `[[auth.tokens]]` entry is a person; `[people.<name>]`
declares one with no token, or gives a token's holder a display name or
another role. People are usually added and changed from Settings → People
instead, which keeps the change in `[state]` and never writes this file.

```toml
[people.ana]
role = "member"
display = "Ana"
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `<name>` | table | | The person's name: letters, digits, `-`, `_` and `.`, at most 64, not starting with `sso-`. It is what the audit log, sessions, `options.person` and `readers` say, and it never changes. |
| `role` | `"member"`, `"viewer"`, `"operator"` | the token's role | What they may do. Required for a person with no token; for a token's holder it wins over the token's role. |
| `display` | string | none | The name people read, 1 to 64 characters. |
| `accounts` | list of strings | `[]` | The addresses of their accounts at the identity provider of [`[auth.oidc]`](#authoidc) ([ADR 84](../adr/0084-provider-accounts-belong-to-people.md)): at most 8, each with one `@`, at most 254 characters, no space; kept and compared in lower case. An address belongs to one person. The first sign-in with one the provider verified (`email_verified`) links that account, by its subject; from then on only that account signs in by that address, until it is unlinked. |
| `removed` | boolean | `false` | Taken out: a token with this name is refused. Written by Settings when a person is removed; in this file, take the token out instead. |

A person with no token signs in with an account at the identity provider, or
gets in by a device an operator lets in for them (Settings → People → the person → Invite a device, or `/device?for=<name>`).

## `[access]`

Who reaches one service, one installed app or one link
([ADR 49](../adr/0049-access-to-services.md)). Empty by default: the role
decides, so a viewer reads every service, an operator operates them and a
member sees none.

The server enforces the rules on every page, route, MCP tool and action: what
somebody is not granted does not exist for them. Events, notifications and the
messages of [`[[comms.events]]`](#commsevents) follow them too
([how](../how-to/follow-events-and-notifications.md#what-the-rules-of-access-leave-out)).
What a rule cannot hide is in the
[security model](../explanation/security.md#what-a-rule-of-access-cuts-and-what-it-cannot).

```toml
[access.services.diary]          # private: ana alone
people = { ana = "operate" }

[access.services.films]          # the household's, but for bo
household = { may = "read", only = ["media"] }
people = { ana = "operate", bo = "none" }

[access.links.family-wiki]       # the [[apps]] entry named "Family Wiki"
household = "open"

[access.televisions.living-room] # the television that signed in as "Living room"
people = { ana = "operate", bo = "operate" }
```

| Table | What it is about |
|---|---|
| `access.services.<id>` | The `[[services]]` entry with that id, also where it is listed among the apps. |
| `access.apps.<id>` | The installed app with that id. Its rule replaces the audience of its manifest and its section. |
| `access.links.<slug>` | The `[[apps]]` entry whose name gives that slug: the name in lowercase, with a hyphen for each run of anything but letters and digits. |
| `access.televisions.<slug>` | A television that signed in, by the name it signed in with, written as a link's. `operate` lets somebody send a game to it ([ADR 50](../adr/0050-playing-games.md)); the other words let nothing more. Whoever it is signed in as may always send to it, and without a rule so may an operator. |

Each table takes:

| Key | Type | Default | Meaning |
|---|---|---|---|
| `people` | table | none | What each person is granted, by the name they sign in with; at most 64. It wins over `household`, also when it is less. |
| `household` | grant | none | What everyone signed in as a person is granted, members included. |
| `agents` | boolean | `false` | Whether an agent or an app acting for a person gets what that person is granted. |

A grant is one of these words, each including the ones before it, or
`{ may = "<word>", only = ["<capability>"] }` to limit it to some
[capabilities](adapters.md) of a service:

| Word | Lets them |
|---|---|
| `none` | Nothing. For one person, takes them out of what the household has. |
| `discover` | Know it is there: its name and its state, never an address, nor the host a [reverse proxy](#forward_auth) serves it at. |
| `open` | Have its address. |
| `read` | Read in paapeOS what it holds. |
| `operate` | Carry out its actions, whatever their role. |

- A rule **replaces** the role for what it names, for operators too. What it
  does not grant is not granted; an empty table grants nobody anything.
- `operate` on one service lets a member or a viewer act there and nowhere else:
  restart its workloads, pause a DNS filter, take a device out of a way in,
  generate an image, update what it runs, watch on a player, wake a gaming
  computer, ask for a title, declare how far it is reached, run an installed
  app's actions ([the whole table](../adr/0049-access-to-services.md#what-operate-means-for-whom-the-role-does-not-act)).
  An operator who is granted less does not act on that service. With `only`, it
  is the actions of those capabilities.
- On the smart home, `operate` is being named in [`[home] people`](#home): what
  `allow` names, never a lock, an alarm or a door.
- A member's screens show the buttons of what they may do. Restarting, updating
  and the network services have no screen open to members: there they act over
  `POST /api/v1/actions/{id}`; a viewer has the buttons.
- Operators read every service in Settings, which they administer, also those a
  rule hides from them everywhere else.
- A program approved for a person (a television, a telephone) gets what that
  person gets; so does an agent or an app where `agents = true`. One that was
  let in as a viewer reads and never acts, whatever its person was granted. A
  machine, and a reader who did not sign in, get nothing of what has a rule.
- Somebody who signs in with the identity provider and is not in `[people]`
  gets, of what has a rule, only what it names for them or for the household.
- A rule does not widen what belongs to one person: `options.person`,
  `options.readers` and a section's `readers` still decide.
- A rule for a service or a link that is not in the configuration is a warning
  in `--check`, not an error. Installed apps are not in the configuration, so a
  misspelt `access.apps` id gives no warning, nor does the name of a television. A capability or a word that does not exist is an
  error.
- Removing a person in Settings takes their name out of every rule.
- The name of somebody made in Settings gives them nothing here: see
  [names of users made in Settings](#names-of-users-made-in-settings). Only
  `none` holds for whoever has the name.
- The rules can be changed without editing this file, in Settings, with
  `paapeos people access` or with the action `access_set`. A service added in
  Settings is private to whoever added it. A rule about a television is
  written in this file only.
- paapeOS decides what paapeOS shows. The product's own address is not behind
  it: whoever knows it reaches the product, which decides by itself who gets
  in. The exception is an application of [`[forward_auth]`](#forward_auth),
  where the reverse proxy asks paapeOS first.

## `[forward_auth]`

One sign-in for the applications behind your reverse proxy
([how](../how-to/put-apps-behind-the-same-provider.md#way-2-forward-authentication-at-the-reverse-proxy),
[ADR 85](../adr/0085-forward-authentication.md)): the proxy asks
`GET /forward-auth` about each request, and paapeOS answers whether the person
is signed in and granted the application
([every answer](api.md#applications-behind-the-reverse-proxy)). Without the
section nothing is asked and nothing changes.

```toml
[forward_auth]
pass_hours = 12
asked_at = ["http://paapeos.internal.example:8080/forward-auth"]

[forward_auth.apps.wiki]
host = "wiki.home.example.org"
name = "Wiki"
link = "wiki"
skip = ["/api/", "/hooks/"]
identity_headers = true
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `pass_hours` | integer | `12` | How long a browser's pass to one application lasts, 1 to 720. It never outlives the session, and is renewed when a page is opened in its second half. |
| `asked_at` | list of strings | `[]` | The addresses at which a reverse proxy asks this server, when they are not under `server.public_url`, each written whole and ending in `/forward-auth`, without a query, a user or a space. `<public_url>/forward-auth` always counts. A route counts as asking this server only when it asks one of these, and the lines of the settings page are filled with the first ([what is seen](../adr/0085-forward-authentication.md#what-is-seen)). |

One table `[forward_auth.apps.<name>]` for each application. A host that no
table names is refused:

| Key | Type | Default | Meaning |
|---|---|---|---|
| `host` | string | required | Its host, exact and in lowercase: no port, no wildcard. The proxy serves it by `https` on port 443. |
| `name` | string | the host | Its name on the sign-in page, 1 to 60 characters. People who have not signed in read it. Without it, the settings show the host to whoever may open the application, and to anybody else the name of the link or the service, or the id of the app. |
| `link`, `service`, `app` | string | exactly one | Whose rule of [`[access]`](#access) decides: the slug of an `[[apps]]` entry, the id of a service, or the id of an installed app. Whoever is granted `open` or more gets in. An `app` must have its rule, `[access.apps.<id>]`, written. |
| `skip` | list of strings | `[]` | Paths the application checks by itself, such as `["/api/"]`: each starts and ends with `/`. **They are let through for anybody.** `"/"` alone is refused. |
| `identity_headers` | boolean | `false` | Tell the application who asks: `Remote-User` (the name), `Remote-Name` (the name people read) and `Remote-Groups` (`operator`, `viewer` or `member`), and `Remote-Email` for who has an account at the identity provider. What is not ASCII is percent-encoded. |

The server refuses to start, and `--check` fails, when:

- `auth.mode` is `"open"`;
- `server.public_url` is not an `https://` address;
- `server.trusted_proxies` is empty: only the proxies named there are answered;
- a host is this server's own, or is named twice;
- a link, a service or the rule of an app does not exist in this file. For the
  same reason a service named here cannot be disabled in Settings. One that
  named only users who were removed there, or made there, is nobody's: its
  application is closed, unless a rule about the service says who gets in.

The key that signs the passes is made once and kept in `[state]`. Without a
`path` there, a restart ends every pass, as it ends every session.

## `[openid_provider]`

Applications that sign people in with paapeOS by themselves, with OpenID Connect
([how](../how-to/sign-in-to-apps-with-paapeos.md),
[ADR 85](../adr/0085-forward-authentication.md#an-openid-connect-provider)).
Without the section nothing is answered ([every answer](api.md#openid-connect-provider)).

```toml
[openid_provider.clients.models]
name = "Models"
secret_file = "/etc/paapeos/secrets/openid-models"
redirect_uris = ["https://models.home.example.org/auth/oidc/paapeos/callback"]
link = "models"
second_factor = true
ask_again_hours = 12
sign_out_uris = []
```

One table `[openid_provider.clients.<id>]` for each application. The id, 1 to 64
letters, digits, `-`, `_` and `.`, is the `client_id` it is given:

| Key | Type | Default | Meaning |
|---|---|---|---|
| `name` | string | the id | Its name on the pages of signing in, 1 to 60 characters. People who have not signed in read it. |
| `secret_file` | path | required | The file with its secret: at least 32 characters, only letters, digits and `-` `.` `_` `~`. Read at start. |
| `redirect_uris` | list of strings | required | Where a browser is sent back to, each a whole `https://` address (`http://` only for `localhost`, `127.0.0.1` and `[::1]`), without a wildcard, a user or a fragment. Compared letter by letter. |
| `sign_out_uris` | list of strings | `[]` | Where a browser may go on to after a sign-out that the application began, as above. |
| `link`, `service`, `app` | string | exactly one | Whose rule of [`[access]`](#access) decides: the slug of an `[[apps]]` entry, the id of a service, or the id of an installed app. Whoever is granted `open` or more enters. An `app` must have its rule, `[access.apps.<id>]`, written. |
| `second_factor` | boolean | `true` | Ask for a code of an authenticator app. Who has none is told how to turn it on, and does not enter. |
| `ask_again_hours` | integer | `12` with `second_factor`, else as long as the session | For how many hours the code, or without `second_factor` the sign-in, counts for the next entry, 0 to 720. `0` asks at every entry; one less than a minute old still counts. After a restart of the server, or a sign-out, the code is asked again. |

The issuer is `server.public_url`, with no `/` at the end. The server refuses to
start, and `--check` fails, when `auth.mode` is `"open"`, `server.public_url` is
not an `https://` address, a secret is missing or short, or a link, a service or
the rule of an app does not exist in this file.

The keys that sign are made at the first use, kept in `[state]` and replaced every
thirty days. Without a `path` there, a restart makes new ones.

## Settings changed here

These keys can be changed from paapeOS (the settings screens, `paapeos
settings`, `POST /api/v1/actions/settings_*`, MCP). The change is kept in
the `[state]` store, never in this file, and wins over it:

| Key | What wins |
|---|---|
| `services.<id>` | The whole `[[services]]` entry with that id: it replaces the file's, or is added after the file's entries. A service can also be disabled (left out) without being forgotten. |
| `network.resolvers`, `network.names` | The whole list. |
| `network.measure` | The value. |
| `comms.routes` | The whole list. It may name only channels of `[comms.channels]`. |
| `server.default_lang`, `server.shell` | The value. |
| `interface.theme`, `interface.sections.<id>` | The value; a section's `order` and `hidden` one by one. |
| `people.<name>` | The person's `role`, `display` and `accounts`, the sections (among `[[sections]]` that name their `readers`) whose `readers.people` name them, or their removal, which also takes them out of every section's readers and every service's `person` and `readers` and every rule of `[access]` ([ADR 44](../adr/0044-people-in-settings.md)). A change that would leave no operator is refused. |
| `access.services.<id>`, `access.apps.<id>`, `access.links.<slug>` | The whole rule. Shown only to an operator person, as `people.*` is. |

Everything else stays in this file only: `[auth]` (but the people of
`people.<name>`), `[forward_auth]`, `[openid_provider]`, `[state]`, `[http]`,
`[server] listen`, `public_url`, `trusted_proxies`, `local_networks` and `title`, `[pool]`,
`[app_platform]`, `[comms]` (but its `routes`), `[actions]`, `[home]`, `[studio]`, `[context]`,
`[network] remote_access`, `query_log` and `measure_networks`, `[[inventory]]`, `[[topology.links]]`, `[[apps]]`,
`[[agents]]`, `[[sections]]`, `[events]` and `[settings]`.

- Every value says where it comes from: **default**, **file** or **changed
  here**; "Back to the file's value" (`settings_reset`) forgets a change.
- A change is checked as a whole (the file and every change together, as
  `--check` checks the file), compared with the version the caller read
  (`conflict` when someone saved meanwhile), audited as `settings.change`
  with the old and the new value, and applied at once. The last 100
  versions are kept; `settings_restore` goes back to one.
- Changing the `url` or the `adapter` of a service that has a `token_file`
  (or a `*_file` option) is refused unless the same change gives the file
  again. A `kubernetes` service given a `url` here must give its own
  `token_file`. A secret is never written: an option named `password`,
  `token`, `secret`, `key` or `api_key` is refused.
- A change that no longer fits this file (a service it changes left the file)
  is left out at start, alone: the server starts with every other one, logs
  which and why, and Settings and `GET /api/v1/settings` (`left_out`) say so.
  [What stands in its place](#a-change-that-does-not-fit-the-file) is closed.
  `paaped --ignore-settings` applies only roster changes on purpose;
  `paaped settings reset`, with the server stopped, forgets every change
  and keeps the history.
- Installed apps learn of a service added or removed here at the next
  restart; everything else applies at once.

See [change settings from paapeOS](../how-to/change-settings-from-paapeos.md).

### A change that does not fit the file

What decides who reaches something is never dropped: it closes, until the
change is repaired, taken back to the file's value, or the file is corrected.

| Change left out | What runs instead |
|---|---|
| `services.<id>` | The file's service, which nobody reaches, whatever its rule; no service when this file has none. |
| `access.*` | A rule that grants nobody anything. |
| `people.<name>`: a section that no longer names its readers | The other sections of that user. |
| `people.<name>`: an account that this file gives to somebody else | The user without accounts at the identity provider. |
| `people.<name>`: a user whose role only this file gave, and does not any more | The user is removed. |
| `network.*`, `comms.routes`, `server.*`, `interface.*` | This file's value. |

Who was removed, and the role of each user, are never left out. When the file
does not pass its checks even with these alone, the server does not start, and
says why.

### Names of users made in Settings

`options.person`, `readers`, `writers` and `agents` of a service, the
`readers` of a section and the rules of `[access]` may name a user who was
made in Settings. By itself that gives them nothing
([ADR 44](../adr/0044-people-in-settings.md)): the name may have been another
person's when the file was written. The server starts, and says each one:

- in its log, at start, and in `paaped --check`;
- in Settings, on **People**, on the user's page and on the service's, with
  the button **Give it here**, which writes in the settings what the file
  says. It is a change like any other: audited, and undone from History. Also
  `paapeos people from-file <name> [<key>]` and the action `people_from_file`;
- in `GET /api/v1/settings` (`named_in_file`), to an operator person.

It is said until it is given or the name leaves the file. Once a service was
changed in Settings, its whole entry comes from there, not from this file. When
it is another account since then, or somebody else's there, what this file says
is not given: link the user on their page. Nor is a service that
[does not fit this file](#a-change-that-does-not-fit-the-file), until it is
repaired. **Give all of it** gives the rest.

### Checking a new file

`paaped --check` reads the settings saved in the server, writes nothing, and
says which version it read. It needs to run where the server runs, and as its
account or as root: it asks the server that runs, or reads its `[state]` when
it is stopped. Anywhere else it says that it checked the file alone. `-` reads
the file from the standard input, so a container checks a new file, with its
own secrets and state, before the file is mounted:

```sh
sudo paaped --check --config new.toml                                         # a service of the system
docker exec -i paapeos paaped --check --config - < new.toml                   # a container
kubectl exec -i -n paapeos deploy/paapeos -- paaped --check --config - < new.toml   # a cluster
```

The new file must have the `[state] path` and the port of the running one:
that is how the server is found.

## `[providers]` (deprecated)

The fixed blocks of earlier versions still work: `paaped` logs a warning and
reads each one as the `[[services]]` entry with the same id. Move each to
`[[services]]`; this section will be removed in a future release.

| Block | Keys | Becomes |
|---|---|---|
| `[providers.prometheus]` | `url` | `adapter = "prometheus"` |
| `[providers.alertmanager]` | `url`, `filter`, `ignore` | `adapter = "alertmanager"` with the same options |
| `[providers.gatus]` | `url` | `adapter = "gatus"` |
| `[providers.kubernetes]` | `url`, `token_file`, `ca_file`, `discover_ingresses`, `longhorn` | `adapter = "kubernetes"` |
| `[providers.vaultwarden]` | `url` | `adapter = "vaultwarden"` |
| `[providers.openai]` | `url`, `name`, `api_key_file` | `adapter = "openai"`, `token_file` |
| `[providers.huggingface]` | `user` | `adapter = "hf-hub"`, `options.author` |
| `[providers.forgejo]` | `url`, `name`, `token_file` | `adapter = "forgejo"` |
| `[providers.plex]` | `url`, `name`, `token_file` | `adapter = "plex"` |

## Environment

| Variable | Meaning |
|---|---|
| `PAAPEOS_CONFIG` | The configuration file, when `--config` is not given. |

The `paapeos` command has its own configuration and variables; see
[the CLI reference](cli.md).
