# Configuration reference

paapeOS reads one TOML file, given by `paaped --config <path>` or the
`PAAPEOS_CONFIG` variable (default `/etc/paapeos/config.toml`). Every section
is optional; a module whose service is missing says "not configured".

[`config.example.toml`](../../config.example.toml) has every section with
comments, and a test parses it, so it always matches this page.

## Rules for the whole file

- **Unknown keys are errors**, in every section, so a typo fails at start
  instead of being ignored. `paaped --config <file> --check` validates a file
  and exits; an error names the key or the service.
- **Addresses** (`url` keys) start with `http://` or `https://`.
- **Secrets never go in the file.** Keys ending in `_file` name a file whose
  content is the secret; API tokens are stored as SHA-256 hashes.
- The file is split between the layers that read it
  ([architecture](../explanation/architecture.md)): `[server]` and `[auth]`
  are read by the web interface, `[http]` by the adapters, `[state]` by the
  state store, and everything else by the kernel.

| Section | Read by | Purpose |
|---|---|---|
| [`[server]`](#server) | `paapeos-web` | Listen address, title, language, refresh |
| [`[http]`](#http) | `paapeos-providers` | Time limit and certificate authorities for the adapters |
| [`[auth]`](#auth) | `paapeos-web` | Open or token mode, API tokens, sessions |
| [`[actions]`](#actions) | `paapeos-core` | Which actions are allowed, and where |
| [`[state]`](#state) | `paapeos-store` | The audit log and health history file |
| [`[[services]]`](#services) | `paapeos-core`, `paapeos-providers` | The service registry |
| [`[[apps]]`](#apps) | `paapeos-core` | Web apps that are not discovered |
| [`[[agents]]`](#agents) | `paapeos-core` | Long-running AI agents |
| [`[[inventory]]`](#inventory) | `paapeos-core` | Machines and devices, as you describe them |
| [`[network]`](#network) | `paapeos-core` | DNS servers to compare |
| [`[context]`](#context) | `paapeos-core` | Notes for the context document for agents |
| [`[providers]`](#providers-deprecated) | `paapeos-providers` | Deprecated; read as `[[services]]` |

## `[server]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `listen` | string | `"0.0.0.0:8080"` | Address and port to listen on. |
| `title` | string | `"paapeOS"` | Name shown in every page title and above the overview. |
| `default_lang` | `"en"`, `"es"`, `"pt"` | `"en"` | Language used when the browser asks for none of the supported ones. |
| `refresh_seconds` | integer | `30` | Seconds between automatic page refreshes; `0` turns it off. Each reader can also turn it off. |
| `deadline_seconds` | integer | `3` | Seconds a page waits for its data (at least 1). When they take longer, the page says it is still loading and asks again; the load goes on meanwhile. |
| `public_url` | string | none | The address people use to reach paapeOS, such as `https://paapeos.example.org`: an `http://` or `https://` address, which may end with a path. Starts the links to approve a device that signs in from another one, and their QR code. Without it they start with the request's `Host`, and `X-Forwarded-Proto` when a reverse proxy sets it. |
| `trusted_proxies` | list of IP addresses | `[]` | The reverse proxies in front of paapeOS, such as `["192.0.2.1"]`. Only a request from one of them may say in `X-Forwarded-For` where its client is (read from the right, skipping these addresses); any other request is taken to come from the address that opened the connection. Used by device sign-in to show where a request came from and to count its limits. |

## `[http]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `timeout_seconds` | integer | `5` | Time limit for each request to a service (at least 1). |
| `extra_ca_files` | list of paths | `[]` | Extra certificate authorities (PEM) to trust, such as an internal CA. The built-in web roots are always trusted; verification cannot be turned off. |

## `[auth]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `mode` | `"open"`, `"token"` | `"open"` | `open`: anyone who reaches the server reads everything; actions still need an operator token. `token`: every route that is not public needs a token or a browser session. |
| `session_hours` | integer | `12` | How long a browser stays signed in when the device is not remembered, from 1 to 9600. |
| `remember_idle_days` | integer | `30` | How long a remembered device stays signed in without being used, from 1 to `remember_max_days`. Each use starts it again. |
| `remember_max_days` | integer | `90` | The longest a remembered device stays signed in, used or not, from 1 to 400 (browsers keep a cookie 400 days at most). Also how long a program signed in with `paapeos login` keeps its credential at most. |
| `tokens` | list of tables | `[]` | The API tokens, as `[[auth.tokens]]` below. Token mode needs at least one. |

Sessions are kept in the `[state]` file when `path` is set: they survive a
restart, and "Remember this device" on the sign-in page lets a browser stay
signed in up to `remember_max_days`, renewed as it is used. Without `path`
they are kept in memory: every session lasts `session_hours` or until the
server restarts, and the sign-in page offers nothing longer. A session ends
when the token it was opened with leaves the configuration, gets another
hash or another role. See [stay signed in on your
devices](../how-to/stay-signed-in.md) and [ADR
9](../adr/0009-remembered-devices.md).

### `[[auth.tokens]]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Who holds the token; what the audit log records. Letters, digits, `-`, `_` and `.`, at most 64, unique. |
| `role` | `"viewer"`, `"operator"` | yes | `viewer` reads; `operator` reads and acts. |
| `sha256` | string | one of the two | The SHA-256 of the token, 64 hexadecimal digits (`paaped token new` prints it). |
| `token_file` | path | one of the two | A file whose content is the token itself (at least 24 characters), read once at start. |

See [token sign-in](../how-to/enable-token-login.md).

## `[actions]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `restart_namespaces` | list of strings | `[]` | Namespaces whose workloads an operator may restart. Empty switches restarting off. Each must be a valid namespace name. |

See [allow the restart action](../how-to/allow-restart.md).

## `[state]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `path` | path | none | The redb file for the audit log, the health history and the browser sessions. Without it they are kept in memory and lost on restart. One process at a time may open it. A file from an earlier release gains the tables it lacks when it is opened. |

The audit log in the file keeps every event: nothing prunes it. Each caller
may ask for at most 10 actions a minute, refusals included, and only the
first attempt over that is recorded, so one token adds at most 11 events a
minute (a few hundred bytes each). To start a new log, stop paaped and move
the file away; the health history starts again with it. In memory the log
keeps the latest 10 000 events, and a refusal is dropped before any event
of an action that was requested, succeeded or failed.
| `history_days` | integer | `7` | Days of health history to keep; `0` keeps none. |
| `sample_seconds` | integer | `60` | Seconds between two health samples of every service (at least 10). |

## `[[services]]`

One block per service. See [add a service](../how-to/add-a-service.md).

| Key | Type | Required | Meaning |
|---|---|---|---|
| `id` | string | yes | Short and unique: lowercase letters, digits and hyphens. Names the service in the API and in the health history. |
| `adapter` | string | yes | The kind of service (`paaped --adapters` lists them): `prometheus`, `alertmanager`, `gatus`, `kubernetes`, `vaultwarden`, `openai`, `hf-hub`, `hangar`, `forgejo`, `plex`, `sonarr`, `radarr`, `qbittorrent`, `seerr`, `web`. |
| `name` | string | no | What people see; the id when not given. |
| `url` | string | per adapter | Where it answers. Required by most adapters; `kubernetes` and `hf-hub` have a default. |
| `token_file` | path | per adapter | File with the token or key, read on every request. Refused on adapters that send no token (`vaultwarden`, `web`); required by `plex`, `sonarr`, `radarr` and `seerr`. |
| `runs_on` | string | no | Where it runs, in your own words; shown on the service map. |
| `category` | string | no | When set, the service is also a tile on the Apps screen, in this group. |
| `health_path` | string | no | Path (starting with `/`) asked to learn whether it answers; `url` itself when not given. |
| `options` | table | no | `[services.options]`: settings only that adapter understands. An unknown option is an error. |

Options by adapter (details in [the adapter reference](adapters.md)):

| Adapter | Option | Type | Default | Meaning |
|---|---|---|---|---|
| `alertmanager` | `filter` | list of strings | `[]` | Matchers passed to the API, e.g. `['severity=~"warning\|critical"']`. |
| `alertmanager` | `ignore` | list of strings | `["Watchdog", "InfoInhibitor"]` | Alert names never shown. `[]` shows everything. |
| `kubernetes` | `ca_file` | path | in-cluster CA | Certificate authority of the API server. |
| `kubernetes` | `discover_ingresses` | boolean | `true` | List Ingress hosts as apps. |
| `kubernetes` | `longhorn` | boolean | `false` | Read Longhorn volumes for the Storage screen. |
| `hf-hub` | `author` | string | none | Only this user's or organization's models. Required without `url`. |
| `qbittorrent` | `username` | string | none | Log in with this user; `token_file` holds the password. |

The capabilities `machines`, `alerts`, `checks`, `cluster`, `volumes` and
`vault` take one service each; `models`, `code`, `media`, `downloads`,
`wanted` and `requests` take any number.

## `[[apps]]`

Web apps that are not discovered from Ingress hosts.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Its name. |
| `url` | string | yes | Where it answers. |
| `category` | string | no (`"apps"`) | The group it is shown in. |

## `[[agents]]`

Long-running AI agents. Each is up when its workload has every replica ready
and, when a `url` is given, the URL answers.

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Its name. |
| `role` | string | no | What it is for, in your words. |
| `url` | string | no | Where it answers. |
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

## `[network]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `names` | list of strings | `[]` | Names to resolve besides the hosts of the apps. |
| `check_app_hosts` | boolean | `true` | Resolve the host of every app on every DNS server. |
| `resolvers` | list of tables | `[]` | The DNS servers, as `[[network.resolvers]]`. Without any, the DNS comparison is not configured. |

### `[[network.resolvers]]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Its name, as shown. |
| `address` | string | yes | IP address, optionally with a port (`10.0.0.53`, `10.0.0.53:5353`, `[2001:db8::1]:53`); port 53 by default. Host names are refused. |

## `[context]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `notes_file` | path | none | A Markdown file put first in the context for agents: house rules, how access works, known limits. Read on every request. Readable by anyone in open mode. |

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
