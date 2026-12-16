# The `paapeos` command

`paapeos` is the command line and terminal interface of paapeOS. It talks to a running server (`paaped`) through its JSON API and its MCP endpoint, with the typed client of `paapeos-client`, so it shows exactly what the server serves. It builds for Linux, macOS and Windows.

```sh
cargo install --path crates/paapeos-cli     # installs the paapeos binary
paapeos login --url https://paapeos.homelab.example
paapeos status
paapeos tui
```

## How it finds the server and the token

Each setting comes from the first of: a command-line option, its environment variable, the configuration file.

| Option | Variable | File key | Meaning |
|---|---|---|---|
| `--url` | `PAAPEOS_URL` | `url` | The server's address (`http://` or `https://`). |
| `--token` | `PAAPEOS_TOKEN` | `token` | An API token, sent as `Authorization: Bearer`. |
| `--token-file` | `PAAPEOS_TOKEN_FILE` | `token_file` | A file whose first line is the token. |
| `--token-cmd` | `PAAPEOS_TOKEN_CMD` | `token_cmd` | A command that prints the token, run by the system shell (`sh -c`, or `cmd /C` on Windows). Use it with a password manager's command line. |
| `--ca-cert` | `PAAPEOS_CA_CERT` | `ca_cert` | An extra certificate authority (PEM) to trust, such as an internal CA. The Mozilla roots are always trusted. |
| `--timeout` | `PAAPEOS_TIMEOUT` | `timeout_seconds` | Time limit for each request, in seconds (10). |
| `--lang` | `PAAPEOS_LANG` | `lang` | `en`, `es` or `pt`, for the command's own text and for the screens the server draws. Then `LC_ALL`, `LC_MESSAGES` or `LANG`; then English. |
| `--no-color` | `NO_COLOR` | `color = false` | No colours. Also when `TERM=dumb` or the output is not a terminal. |
| `--config` | `PAAPEOS_CONFIG` | | The configuration file. |
| `--json` | | | Print JSON instead of text. |

Of the three token sources, the first one set wins, command line before file. A token on the command line shows in the process list; prefer `paapeos login`, a token file or a token command.

The configuration file is `config.toml` in a `paapeos` folder of the user's configuration directory:

| System | File |
|---|---|
| Linux, BSD | `$XDG_CONFIG_HOME/paapeos/config.toml`, by default `~/.config/paapeos/config.toml` |
| macOS | `~/Library/Application Support/paapeos/config.toml` |
| Windows | `%APPDATA%\paapeos\config.toml` |

```toml
url = "https://paapeos.homelab.example"
token_cmd = "pass show homelab/paapeos"   # or token = "...", or token_file = "..."
ca_cert = "/etc/ssl/homelab-ca.pem"
timeout_seconds = 10
lang = "en"
color = true
refresh_seconds = 15   # paapeos tui
mouse = false          # paapeos tui
```

`paapeos login` writes this file. On Unix it is created readable only by its owner (mode 600, in a folder of mode 700), and any command warns when a file that holds a token can be read by others.

## Output

Without `--json`, module commands draw the module's screen, the same blocks as the web interface, as text: aligned tables, bars for meters, and a symbol for every state, so nothing depends on colour alone:

| Symbol | Meaning |
|---|---|
| `●` | up, healthy, nothing to do (green) |
| `▲` | degraded, a warning (amber) |
| `✖` | down, failed (red) |
| `○` | unknown, empty, not configured (dim) |
| `↻` | an action you may take (a restart) |

Text from the server is cleaned before it is printed: control characters (escape sequences, carriage returns) and bidirectional overrides are shown escaped (`\x1B`), so a provider cannot move the cursor or recolour the terminal.

With `--json`, every command prints JSON on standard output: module commands print the JSON API's answer as the server sent it (`/api/v1/<module>`), so the shape is the one documented in [the API reference](api.md). An error is printed as `{"error": {"kind": "...", "message": "..."}}`.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Done. |
| 1 | Any other error (configuration, an unexpected answer). |
| 2 | Usage: a wrong argument, no server configured, a confirmation that needs a terminal. |
| 3 | Not signed in, or not allowed (HTTP 401 or 403). |
| 4 | Not found (HTTP 404), such as an unknown service in `history`. |
| 5 | The server cannot be reached, or took too long. |
| 6 | An action was refused or failed (the audit event says why), or an MCP tool reported a failure. |
| 130 | Cancelled at the confirmation question. |

## Commands

### `paapeos status`

The overview: overall health, a few numbers and what needs attention. Alias: `overview`. `--json` prints `/api/v1/overview`.

### `paapeos apps`

Every web app with its address, where it was found and whether it answers. `--json`: `/api/v1/apps`.

### `paapeos infra`

Machines (CPU, memory, disk), cluster nodes, workloads with ready and desired replicas, scheduled jobs and failed runs. An operator sees `↻ Restart` on the workloads they may restart. `--json`: `/api/v1/infra`.

### `paapeos storage`

Filesystems, storage pools, disks with their SMART health, storage claims and replicated volumes. `--json`: `/api/v1/storage`.

### `paapeos monitoring`

Firing alerts and every health check. `--json`: `/api/v1/monitoring`.

### `paapeos media`

Media libraries, what is playing, downloads, missing items and requests waiting for approval. `--json`: `/api/v1/media`.

### `paapeos code`

Repositories on each code host. `--json`: `/api/v1/code`.

### `paapeos ml`

Model sources and their models, and the download queue of each hub that has one (counts, the first transfers with their progress, and a link to the hub). `--json`: `/api/v1/ml`.

### `paapeos vault`

Whether the password vault answers. Never secrets. `--json`: `/api/v1/vault`.

### `paapeos agents`

AI agents with their workload and health. `--json`: `/api/v1/agents`.

### `paapeos dns`

How each DNS server resolves every name that matters, load balancer addresses and ingress routes. Alias: `network`. `--json`: `/api/v1/network`.

### `paapeos services`

The service map: every registered service, its adapter, what it feeds and whether it answers. `--json`: `/api/v1/services`.

### `paapeos inventory`

The machines and devices as the owner declared them in `[[inventory]]`: address, role, system and what runs there. `--json`: `/api/v1/inventory`.

### `paapeos adapters`

The kinds of service this server can talk to, with what each provides. `--json`: `/api/v1/adapters`.

### `paapeos context`

The Markdown document for agents (`/api/v1/context`): the owner's notes, then the live state of every module. `--json` wraps it as `{"context": "..."}`.

### `paapeos alerts`

Only the alerts firing now, by severity. `--json` prints the `alerts` section of `/api/v1/monitoring`.

### `paapeos audit [--limit N]`

The audit log, newest first: who did what, to what, when, and how it ended (50 events by default; the server allows at most 1000). `--json`: `/api/v1/audit`.

### `paapeos history <service> [--limit N]`

One service's health samples, newest first (30 by default). The service is its id, as `paapeos services --json` lists it. Exit code 4 for a service the server does not know. `--json`: `/api/v1/history/{service}`.

### `paapeos whoami`

Who the server thinks you are: the token's name and role, and the access mode. `--json`: `/api/v1/whoami`.

### `paapeos sessions list`

The browsers and devices signed in to the server that the token may see: every one for an operator token, the token's own otherwise. Each row has the session's id, the device (marked when it is this device, a program signed in with `paapeos login`, or remembered), who it signed in as, when it was last used and when it ends unless it is used again. A note says so when the server keeps sessions in memory, where they end with the server. Never a secret. `--json` prints `GET /api/v1/sessions`.

### `paapeos sessions revoke <id>`

Signs one browser or device out at its next request; the others stay signed in. The server audits it (`session.revoke`). Exit code 4 for a session that does not exist or that the token may not see. See [stay signed in on your devices](../how-to/stay-signed-in.md).

### `paapeos routes`

Every route the server answers, with its access rule. `--json`: `/api/v1/routes`.

### `paapeos version`

The server's name and version, and this command's. `--json`: `/api/v1/version` with a `client` field added.

### `paapeos ping`

The liveness probe (`/healthz`), which needs no token. Use it to check the address and the certificate.

### `paapeos restart <namespace>/<kind>/<name> [--yes]`

A rolling restart of a Deployment, StatefulSet or DaemonSet, the way `kubectl rollout restart` does it: every replica is replaced, one at a time. The kind is written in any case (`web/deployment/site`).

It asks `[y/N]` first; `--yes` (`-y`) skips the question, and without a terminal the question cannot be asked, so `--yes` is required in scripts. It needs an operator token and a namespace the owner allowed (`[actions] restart_namespaces`); the server audits every attempt. A refused or failed restart prints the audit event and exits with code 6. `--json` prints `{"status": 200, "event": {...}}`.

### `paapeos call [<tool> [<json>]]`

A bridge to the MCP endpoint, for agents and scripts that cannot speak MCP. Without a tool, lists the tools (destructive ones are marked `▲`); `--json` prints their names, descriptions and input schemas. With a tool, calls it with the arguments given as a JSON object:

```sh
paapeos call infra --json
paapeos call restart_workload '{"namespace":"web","kind":"Deployment","name":"site"}'
```

`call` asks for no confirmation: the server enforces the role and audits the action. A tool that reports a failure exits with code 6.

### `paapeos login [--device | --prompt]`

Saves the server's address and a credential in the configuration file (mode 600). Any other token setting in the file is removed.

**Approved from another device.** In a terminal, when no token is given, `paapeos login` asks the server for a code and shows it with the address to approve it, then waits:

```text
$ paapeos login --url https://paapeos.homelab.example
On a device where you are signed in, open https://paapeos.homelab.example/device and enter the code BCDF-GHJK
Or open this link there: https://paapeos.homelab.example/device?code=BCDF-GHJK
Waiting for approval; the code expires in 10 min…
● Signed in as phone (viewer) with a credential of this device. Saved to ~/.config/paapeos/config.toml.
```

A person signed in on that device sees what asks and approves it with a role no higher than theirs. The command line gets a credential of its own (`paapeos_device_…`), listed and revoked like any session (`paapeos sessions`); it lasts `[auth] remember_idle_days` without use and `remember_max_days` at most. `--device` does this anywhere, even with a token set or no terminal; with `--json` the code goes to the standard error. See [sign in on a new device](../how-to/sign-in-on-a-new-device.md).

**With a token.** A token from `--token`, `PAAPEOS_TOKEN`, `--token-file` (the path is saved, not the token), `--token-cmd` (the command is saved, not the token) or standard input, or typed at the prompt `--prompt` shows (it does not echo), is checked against the server (`/api/v1/whoami`) first; nothing is written for a token the server does not accept.

```sh
paapeos login --url https://paapeos.homelab.example
paapeos login --url https://paapeos.homelab.example --prompt
paapeos login --url https://paapeos.homelab.example --token-cmd "pass show homelab/paapeos"
```

### `paapeos logout`

Removes `token`, `token_file` and `token_cmd` from the configuration file, and keeps everything else. When the file holds a credential this device got by being approved from another one (`paapeos_device_…`), `logout` first revokes it on the server (`DELETE /api/v1/sessions/{id}`), so a copy of the file stops working too. If the server cannot be reached, the file is cleaned all the same and a warning names the session to revoke with `paapeos sessions revoke` or on the Devices page; `--json` gives it as `warning`. A new `paapeos login` that replaces such a credential revokes it the same way.

### `paapeos ui <module>`

Any module's screen by its slug (`overview`, `apps`, `media`, `code`, `agents`, `network`, `infra`, `storage`, `monitoring`, `ml`, `vault`, `services`). `--json` prints the screen's blocks as the server sent them (`/api/v1/ui/{module}`), translated into `--lang`: what a new front end draws.

### `paapeos tui [--interval SECONDS] [--mouse] [--module MODULE]`

The interactive terminal interface: a sidebar of modules (tabs on terminals narrower than 96 columns), the open module's screen, and a footer of keys. It refreshes the open module every `--interval` seconds (15; or `refresh_seconds`) without blocking the keys. `--mouse` (or `mouse = true`) lets a click select a module or a line, and the wheel scroll. It refuses to start when `TERM=dumb` or the input or output is not a terminal, and suggests `paapeos ui <module>`. See [the terminal interface design](../explanation/tui-design.md) for its keys and rules.

### `paapeos completions <shell>`

Prints a completion script for `bash`, `zsh`, `fish`, `powershell` or `elvish`:

```sh
paapeos completions bash > ~/.local/share/bash-completion/completions/paapeos
paapeos completions zsh > "${fpath[1]}/_paapeos"
paapeos completions fish > ~/.config/fish/completions/paapeos.fish
paapeos completions powershell >> $PROFILE
```

## See also

- [Parity](cli-tui-parity.md): which command reaches each route of the server.
- [HTTP API](api.md) and [MCP](mcp.md): the routes, tokens and tools.
