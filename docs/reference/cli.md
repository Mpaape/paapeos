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
| `--verbose` | | | When a command fails, also say what the machine said about it. |
| `--state-dir` | `PAAPEOS_STATE_DIR` | | Where reports of failures wait to be sent. By default `paapeos` in the user's state directory (`$XDG_STATE_HOME`, `~/.local/state`), or in the local data directory on macOS and Windows. |

Of the three token sources, the first one set wins, command line before file. The file's is sent only to the server of the file's `url` (same scheme, host and port). A token on the command line shows in the process list; prefer `paapeos login`, a token file or a token command.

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
motion = true          # paapeos tui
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

With `--json`, every command prints JSON on standard output: module commands print the JSON API's answer as the server sent it (`/api/v1/<module>`), so the shape is the one documented in [the API reference](api.md). An error is printed as `{"error": {"kind": "...", "message": "...", "code": "..."}}`, `code` only when the server failed or could not be reached.

A command that fails says on standard error what happened, what to do and a short code ([ADR 60](../adr/0060-failures-and-reports.md)), in the language of `--lang`. A server that explains a refusal in its own words is quoted.

```
paapeos: The server is not answering.
  It may be turned off or restarting, or this computer may be off the network. Check the address, then try again.
  Code C-NET-000 · --verbose says the cause · paapeos report sends it to your server
```

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Done. |
| 1 | Any other error (configuration, an unexpected answer). |
| 2 | Usage: a wrong argument, no server configured, a confirmation that needs a terminal. |
| 3 | Not signed in, or not allowed (HTTP 401 or 403), including what the machine pool's policy does not allow: a change by a viewer, a task its profile does not allow. |
| 4 | Not found (HTTP 404), such as an unknown service in `history`, or a machine or task the pool does not have. |
| 5 | The server cannot be reached, or took too long. |
| 6 | An action was refused or failed (the audit event says why), an MCP tool reported a failure, the machine pool refused (it is off, or the task or machine is not in a state that allows it), or a task followed with `--follow` did not succeed. |
| 130 | Cancelled at the confirmation question. |

## Commands

### `paapeos status`

The overview: overall health, a few numbers and what needs attention. Alias: `overview`. `--json` prints `/api/v1/overview`. On a terminal, when the server's screens have [figures](blocks.md#figure), it draws what is worst, the last 24 hours and one area a module, as [`paapeos tui`](../explanation/tui-design.md#the-overview) does. Into a pipe or a file it is always lines of text.

### `paapeos apps`

Every web app with its address, where it was found and whether it answers. `--json`: `/api/v1/apps`.

### `paapeos machines`

Machines (CPU, memory, disk), cluster nodes, workloads with ready and desired replicas, scheduled jobs and failed runs. Alias: `infra`. An operator sees `↻ Restart` on the workloads they may restart. `--json`: `/api/v1/infra`.

### `paapeos storage`

Filesystems, storage pools, disks with their SMART health, storage claims and replicated volumes. `--json`: `/api/v1/storage`.

### `paapeos monitoring`

What needs a person, grouped as in the overview (stopped first), and how many health checks are in order. `--json`: `/api/v1/monitoring`.

### `paapeos media`

Media libraries, what is playing, downloads, missing items and requests waiting for approval. `--json`: `/api/v1/media`.

### `paapeos code [--tab projects|repositories] [--filter TEXT]`

Repositories on each code host. With `--tab` or `--filter`, draws the code's tab as the web page does: projects, or every repository, filtered by `--filter` when given (which selects the repositories tab when `--tab` is left out). `--json`: `/api/v1/code`, or the tab's screen.

### `paapeos ml`

Model sources and their models, and the download queue of each hub that has one (counts, the first transfers with their progress, and a link to the hub). `--json`: `/api/v1/ml`.

### `paapeos vault`

Whether the password vault answers. Never secrets. `--json`: `/api/v1/vault`.

### `paapeos agents`

AI agents with their workload and health. `--json`: `/api/v1/agents`.

### `paapeos addresses`

How each DNS server resolves every name that matters, load balancer addresses and ingress routes. Alias: `dns`. `--json`: `/api/v1/network`.

### `paapeos network`

Ports and network health checks probed by paapeOS, bandwidth per interface from monitoring systems, the built-in scheduled speed test with its kept history and latest results from Speedtest Tracker servers. Alias: `networking`. An operator sees the `Run now` command in the built-in speed test row: in `paapeos tui` Enter asks for confirmation and queues a background run; from a shell, `paapeos command '{"action":"call","id":"networking_speedtest","arguments":{}}'` or `paapeos actions run networking_speedtest` does the same, audited. `--json`: `/api/v1/networking`.

### `paapeos tools`

The service map: every registered service, its adapter, what it feeds and whether it answers. Alias: `services`. `--json`: `/api/v1/services`.

### `paapeos topology`

Shows resources, health, connections, ports, layers and sources.
Use `paapeos topology --view compute` to select a layer. Other choices
are `physical`, `logical`, `applications` and `storage`. Add `--json`
for the filtered `/api/v1/infra/topology` response.
The interactive diagram and SVG download are on `/infra/topology`.

### `paapeos inventory`

The machines and devices as the owner declared them in `[[inventory]]`: address, role, system and what runs there. `--json`: `/api/v1/inventory`.

### `paapeos adapters`

The kinds of service this server can talk to, with what each provides. `--json`: `/api/v1/adapters`.

### `paapeos context [--full]`

The Markdown document for agents (`/api/v1/context`): the owner's rules, then the live state of every module, fenced as data. `--full` adds the declared machines and the route catalog. `--json` wraps it as `{"context": "..."}`.

### `paapeos alerts`

What needs a person now, by state, stopped first, each kind counted on one line with what it is and since when, on the clock of this computer. `--json` prints the `attention` list of `/api/v1/monitoring`.

### `paapeos audit [--limit N] [--actor NAME] [--action VERB] [--target TEXT] [--since TIME] [--outcome OUTCOME]`

The audit log, newest first: who did what, to what, when, through which front end, and how it ended (50 events by default; the server allows at most 1000). The filters are those of `/api/v1/audit`: `--actor phone/hermes`, `--action credential.create`, `--target` (contained in the target), `--since 2026-12-17T00:00:00Z`, `--outcome succeeded|refused|failed|requested`. A caller's reason is shown in «quotes»: it is the caller's own words, untrusted. `--json`: `/api/v1/audit` with the same filters.

### `paapeos agents new <name> [--kind agent|client|machine|app] [--role member|viewer|operator] [--expires-in-days N] [--reads messages,photos,study,files,apps] [--reason TEXT]`

Issues a credential for a program, kept in the server's internal database (ADR 22): the program gets a name of its own in the audit log, and its token is printed once, alone on the last line, to copy or pipe. The role is viewer by default and never above your own. `--reads` grants it your own messages, photos, study decks, files or screens of installed apps with their buttons (ADR 31, 36, 52), nothing by default; `messages` also lets it reply as you and mark messages read, and `study` add, answer and remove your decks and cards; only you, signed in as yourself, can grant what is yours. An operator issues any; anyone else signed in as themselves issues, for an `agent` or a `client` of their own, at most eight, and a member passes `--role member` ([ADR 52](../adr/0052-what-a-program-of-ones-own-reads.md)). Audited, with the reason given. Without a subcommand, `paapeos agents` is the Agents module as before. `--json`: `POST /api/v1/credentials`.

### `paapeos agents list`

Every credential of a program: id, name and role, kind, who issued it, when it ends. Never a token. An operator sees every one, anyone else their own. `--json`: `GET /api/v1/credentials`.

### `paapeos agents revoke <id> [--reason TEXT]`

Revokes a credential: the program's next request is refused, without a restart. Audited, with the reason given. Exit code 4 for no such credential. `--json`: `DELETE /api/v1/credentials/{id}`.

### `paapeos history <service> [--limit N]`

One service's health samples, newest first (30 by default). The service is its id, as `paapeos tools --json` lists it. Exit code 4 for a service the server does not know. `--json`: `/api/v1/history/{service}`.

### `paapeos whoami`

Who the server thinks you are: the token's name and role, and the access mode. `--json`: `/api/v1/whoami`.

### `paapeos devices invite --role <role> --name <device>`

Print a private one-time link (`https://…/device/enrol#<ticket>`) and a
QR code of it for a remembered device, with the invitation's id, which
names it in the audit log. Opening the link shows a page with a button;
only the button spends it.
Requires the operator's personal API token and persistent sessions.
Choose member, viewer or operator and a label of up to 40 characters.
`--json` prints the secret `url`, the `id` and `expires_in` (600 seconds).
See [first device](../how-to/sign-in-on-a-new-device.md#first-device).

### `paapeos devices approve <code> [--role <role>] [--remember] [--name <program>] [--yes]`

Approve the code shown on a device you recognise. Use your personal
API token. It first shows what asks (a browser or a program, its rough
name, the address it came from and when) and asks before approving;
`--yes` approves without looking, for programs, and off a terminal the
command refuses without it. The role defaults to viewer or your own role if lower.
Use `--remember` to keep a browser signed in and `--name` to name a program.

### `paapeos devices list`

Running `paapeos devices` also lists devices. `sessions` remains an alias for `devices`.

The browsers and devices signed in to the server that the token may see: every one for an operator token, the token's own otherwise. Sessions of one person and device are one row, with every session's id, the device (marked when it is this device, a program signed in with `paapeos login`, or remembered), who it signed in as, when it was last used and when it ends unless it is used again. When some are not used for seven days, it says how many and how to sign them out. A note says so when the server keeps sessions in memory, where they end with the server. Never a secret. `--json` prints `GET /api/v1/sessions`.

### `paapeos devices revoke <id>`

Signs one browser or device out at its next request; the others stay signed in. The server audits it (`session.revoke`). Exit code 4 for a session that does not exist or that the token may not see. See [stay signed in on your devices](../how-to/stay-signed-in.md).

### `paapeos devices revoke-idle [--yes]`

Signs out every session that has not been used for seven days, keeping this device signed in. Asks first; `--yes` skips the question, which a script without a terminal needs. Each revocation is audited (`session.revoke`).

### `paapeos routes`

Every route the server answers, with its access rule. `--json`: `/api/v1/routes`.

### `paapeos version`

The server's name and version, and this command's. When this command is older than the server it says so and how to update; the terminal interface shows the same warning. `--json`: `/api/v1/version` with a `client` field added.

### `paapeos schema`

The JSON Schema (draft 2020-12) of the public JSON types: screens and their blocks, events, sections, the error envelope. Always JSON. The server must announce the `schema` feature; an older one is reported as incompatible (exit code 1, `--json` kind `incompatible`) instead of answering 404. See [compatibility](compatibility.md).

### `paapeos docs [<page>]`

The reference pages, compiled into this program: no server, no token. Without a page, their slugs and titles; with one, its Markdown, such as `paapeos docs compatibility`. A server serves the same pages at `/api/v1/docs/{slug}` and as MCP resources. Exit code 2 for a page that does not exist. `--json`: `{"pages": [{"slug", "title"}]}`, or `{"slug", "title", "text"}`.

### `paapeos ping`

The liveness probe (`/healthz`), which needs no token. Use it to check the address and the certificate.

### `paapeos restart <source>/<scope>/<kind>/<name> [--yes]`

A rolling restart of a workload: every instance is replaced, one at a time (for Kubernetes, what `kubectl rollout restart` does). `source` is the `[[services]]` id `paapeos machines` shows, `scope` its scope there (a Kubernetes namespace), `kind` a neutral kind (`service`, `replicated`, `per_machine`, `unit`, `virtual_machine`; the older `deployment`, `statefulset` and `daemonset` are still read): `cluster/web/service/site`. When one service can restart workloads, the source may be left out (`web/service/site`).

It asks `[y/N]` first; `--yes` (`-y`) skips the question, and without a terminal the question cannot be asked, so `--yes` is required in scripts. It needs an operator token and a scope the owner allowed for that source (`[actions.allowed_scopes]`); the server audits every attempt. A refused or failed restart prints the audit event and exits with code 6. `--json` prints `{"status": 200, "event": {...}}`.

### `paapeos workload <source>/<scope>/<name> [--logs [--tail <n>]]`

Why a workload is, or is not, running (ADR 24): its instances with their phase, readiness, restarts and reason (crash loop, out of memory, image, storage), what to do first, and its recent events. With `--logs`, also its last lines (`--tail`, 200 by default, at most 1000), which needs an operator token: the server bounds them in bytes and time, hides what looks like a secret and audits the read. Reasons, events and log lines are written by the workload and its source: control characters in them are shown escaped, never sent to the terminal. `--json` prints `{"diagnosis": {...}, "logs": {...} | null}`.

### `paapeos call [<tool> [<json>]]`

A bridge to the MCP endpoint, for agents and scripts that cannot speak MCP. Without a tool, lists the tools (destructive ones are marked `▲`); `--json` prints their names, descriptions and input schemas. With a tool, calls it with the arguments given as a JSON object:

```sh
paapeos call infra --json
paapeos call restart_workload '{"source":"cluster","scope":"web","kind":"service","name":"site"}'
paapeos call media_find '{"query":"A Film"}'
```

`call` asks for no confirmation: the server enforces the role and audits the action. A tool that reports a failure exits with code 6.

### `paapeos settings [show|open|history|service|disable|enable|remove|network|interface|reset|restore]`

The settings changed from paapeOS over the configuration file
([ADR 30](../adr/0030-settings.md), [configuration](configuration.md#settings)).
Reading needs a viewer's token; every change an operator's (an agent's
credential only when `[settings] agents` names it). Pass `--version N`, the
version shown by `paapeos settings show` or the screen being changed, so a
change someone made meanwhile is refused (`conflict`) instead of overwritten;
without it, the current version is read just before acting. The people part
and the `people.*` and `access.*` values are shown only to an operator person.

```sh
paapeos settings                                   # every value, its origin and the file's value
paapeos settings open services wiki                # one part's screen, or one service
paapeos settings open reports                      # the failures people reported (operators)
paapeos settings service wiki --adapter web --url https://wiki.example.org --test
paapeos settings service wiki --adapter web --url https://wiki.example.org
paapeos settings service films --url http://192.0.2.21:32400 --token-file /srv/paapeos/plex.token
paapeos settings disable films                     # enable takes it back; remove forgets one added here
paapeos settings network --resolver "router 192.0.2.1" --resolver "filter 192.0.2.53"
paapeos settings network --measure off             # the network stops measuring itself
paapeos settings interface --default-lang pt --theme dark --shell on --hide ml --order media=5
paapeos settings reset server.default_lang         # back to the file's value
paapeos settings history
paapeos settings restore 3
```

After `service`, `--url` and `--token-file` are the service's
(`--service-url` and `--service-token-file` say the same). The server's go
before `settings`, in the environment or in the configuration.

- `service` changes only the fields given. `--test` checks the whole
  configuration, asks the service, and changes nothing. Changing `--url`
  (or `--adapter`) of a service that has a credential file needs
  `--token-file` again (`""` sends none); a file may only be one the
  configuration already gives that service, or one inside `[settings]
  files_dir`.
- A new service is private to you, or to `--private-to NAME`;
  `paapeos people access` lets others.
- `history` shows the same list by day as the History part of Settings, naming what changed in words and the versions to go back to.
- `remove` and `restore` ask first; `--yes` skips it. The question of `restore` lists what going back undoes.

### `paapeos people [list|show|add|rename|role|sees|accounts|remove|invite|sign-out|link|from-file|access|programs]`

The people of the house, their devices and accounts, and the programs
([ADR 44](../adr/0044-people-in-settings.md),
[how to](../how-to/manage-people.md)). Reading the roster needs an operator
person's token; every change an operator's. A change of a person is a change
of settings: pass `--version N` from the screen or `paapeos settings show`
being changed (without it, the current version is read just before acting),
is audited as `settings.change`, and is undone with
`paapeos settings restore`. No token is shown, but once, by `programs new`.

```sh
paapeos people                                     # name, role, devices, origin; the programs
paapeos people show ana                            # what ana sees, her devices, her accounts
paapeos people add ana --role member --display "Ana" --test
paapeos people add ana --role member --display "Ana"
paapeos people add bo --role member --account bo@example.org   # signs in with the identity provider; repeat --account
paapeos people accounts ana ana@example.org        # exactly these addresses; none takes every one away
paapeos people accounts ana --unlink ana@example.org   # the next sign-in links it anew; asks first, --yes skips it
paapeos people invite ana                          # a single-use link and QR code for ana's device
paapeos people invite ana BCDF-GHJK                # the code ana's new device shows; --yes skips the question
paapeos people sees ana games files                # exactly these sections (of those that name their readers)
paapeos people link ana photos-ana --as owner      # theirs alone; --as reader shares it; --unlink
paapeos people from-file ana services.photos --test   # what the file gives the name of a user made in Settings
paapeos people from-file ana                       # all of it
paapeos people access ana                          # what ana may use, and why
paapeos people access ana --service films --may read --only media --test
paapeos people access ana --service films --may none   # takes it away
paapeos people access --household --link "Family Wiki" --may open
paapeos people access ana --service films --agents on  # programs get what their person has
paapeos people rename ana "Ana Souza"
paapeos people role ana viewer                     # her devices sign in again
paapeos people sign-out 0123456789abcdef0123456789abcdef
paapeos people remove ana                          # asks first; --yes skips it
paapeos people programs                            # list; programs new NAME, programs revoke ID
```

- `invite` needs your own personal token (an operator's), which is the
  proof. Without a code it calls `POST /api/v1/device/invite` with `person`
  and prints a link and its QR code, valid once for ten minutes: whoever
  opens it first signs in as them (`--json` prints the link alone). In a
  browser it is `/device/invite?for=NAME`. With the code a device shows, it
  shows what asks and asks before letting it in (`--remember`, `--yes`), and
  calls `POST /api/v1/device/approve`; in a browser, `/device?for=NAME`, which
  asks for the code and, for a program let in as an administrator, also to
  confirm that it is you. The person is told.
- `remove` and `role` are refused when they would leave the server without
  an operator, or take away your own role while no other operator exists.

### `paapeos actions [list|run|operation]`

The [action catalog](api.md#action-catalog) of the server: every action it
offers now, native and granted to apps, from the server itself, so an action
created tomorrow runs with this build.

```sh
paapeos actions                                   # the list: id, role, what it takes
paapeos actions run restart_workload namespace=web kind=Deployment name=site --wait
paapeos actions run pool_submit --arguments "$(cat task.json)" --dry-run
paapeos actions run pool_cancel task=7 --idempotency-key cancel-7 --yes
paapeos actions run app.bookmarks.cover bookmark=1 private=true --file picture=cover.jpg
paapeos actions run media_request source=requests kind=movie id=603 confirm=true
paapeos actions run media_subtitle source=subtitles kind=film tmdb=603 imdb=tt0133093 language=pt confirm=true --wait
paapeos actions operation op-3f2a9c0d1e4b5a67 --wait
```

- `run <id> [NAME=VALUE]...` reads each value by the type the catalog gives
  it (a whole number, `true` or `false`, JSON for a structured value, text);
  `--arguments` takes them as one JSON object first. An action with a
  confirmation question asks it `[y/N]`; `--yes` (`-y`) skips it, and
  without a terminal it is required.
- `--dry-run` only checks and says what would happen, for the actions that
  can (`restart_workload`, and `pool_submit`, which names the machine the
  scheduler would choose); nothing changes and nothing is recorded.
- `--idempotency-key KEY` runs the action once however often the command is
  sent again with the same key: the second time prints the first
  operation.
- `--wait` asks for the operation until it ends: a restart ends when every
  replica is ready again. `operation <id>` prints where one of your
  operations stands.

It prints the operation (`op-... restart_workload: running · ...`), or the
operation as JSON with `--json`. An operation that failed, was refused or
ended uncertain exits with code 6. A refusal prints `kind: message` and the
hint on standard error; with `--json` it prints `{"error": {...}}`, the
[error envelope](errors.md) as the server sent it. Its exit code follows
the kind: 3 for `unauthorized`, `forbidden` and `not_granted`, 4 for
`not_found` and `unknown_action`, 1 for `unavailable`, 6 for the others.

### `paapeos login [--device | --prompt]`

Saves the server's address and a credential in the configuration file (mode 600). Any other token setting in the file is removed. A certificate authority given with `--ca-cert` or `PAAPEOS_CA_CERT` is saved too, as an absolute path in `ca_cert`, so that the commands that follow trust the same server; its fingerprint is shown the first time. Without one, at a server whose certificate this computer cannot check, the command shows the authority the server gives, asks whether its fingerprint is the one a device signed in shows, and keeps it beside the configuration file. Off a terminal it refuses instead.

**Approved from another device.** In a terminal, when no token is given, `paapeos login` asks the server for a code and shows it with the address to approve it, then waits:

```text
$ paapeos login --url https://paapeos.homelab.example
On a device where you are signed in, open https://paapeos.homelab.example/device and enter the code BCDF-GHJK
Or open this link there: https://paapeos.homelab.example/device?code=BCDF-GHJK
Waiting for approval; the code expires in 5 min…
● Signed in as phone (viewer) with a credential of this device. Saved to ~/.config/paapeos/config.toml.
```

A person signed in on that device sees what asks and approves it with a role no higher than theirs. The command line gets a credential of its own (`paapeos_device_…`), listed and revoked like any session (`paapeos devices`); it lasts `[auth] remember_idle_days` without use and `remember_max_days` at most. `--device` does this anywhere, even with a token set or no terminal; with `--json` the code goes to the standard error. See [sign in on a new device](../how-to/sign-in-on-a-new-device.md).

**With a name and a password.** `paapeos login --user NAME` asks for the password of that user, at a prompt that does not echo, or takes it as the first line of the standard input. For a user with two-step verification it then asks for the code of the authenticator app, or a recovery code: at the terminal, or as the next line of the input ([ADR 90](../adr/0090-a-second-factor.md)). A wrong code is asked again at a terminal, up to five times. The credential is this device's own, as with an approval.

**With a token.** A token from `--token`, `PAAPEOS_TOKEN`, `--token-file` (the path is saved, not the token), `--token-cmd` (the command is saved, not the token) or standard input, or typed at the prompt `--prompt` shows (it does not echo), is checked against the server (`/api/v1/whoami`) first; nothing is written for a token the server does not accept.

```sh
paapeos login --url https://paapeos.homelab.example
paapeos login --url https://paapeos.homelab.example --prompt
paapeos login --url https://paapeos.homelab.example --token-cmd "pass show homelab/paapeos"
```

### `paapeos logout`

Removes `token`, `token_file` and `token_cmd` from the configuration file, and keeps everything else. When the file holds a credential this device got by being approved from another one (`paapeos_device_…`), `logout` first revokes it on the server (`DELETE /api/v1/sessions/{id}`), so a copy of the file stops working too. If the server cannot be reached, the file is cleaned all the same and a warning names the session to revoke with `paapeos devices revoke` or on the Devices page; `--json` gives it as `warning`. A new `paapeos login` that replaces such a credential revokes it the same way.

### `paapeos pool [machines|show|enroll|drain|resume|label|remove|bundles]`

The machine pool: machines of any architecture and system that joined to run tasks. The pool is off unless the server's configuration turns it on (`[pool] enabled = true`); while it is off, the reads say so and every other command exits with code 6. Reading needs a viewer token; everything else needs an operator token, and the server audits it. A first walk through: [add a machine to the pool](../tutorials/add-a-machine-to-the-pool.md); the program the machines run: [`paapeos-agent`](agent.md); the routes these commands call: [machine pool API](pool-api.md).

- `paapeos pool` alone: how many machines take work, how many tasks run, wait or wait for an operator, then the machines and the newest tasks. `--json`: `{"machines": ..., "tasks": ...}`, the answers of `/api/v1/pool/machines` and `/api/v1/tasks`.
- `paapeos pool machines` (`ls`): every machine, whether the server hears from it (online, late, offline; draining), its CPU and memory in use, what is free for tasks after the reservations, how many tasks it holds, its system and when it was last heard from. `--json`: `/api/v1/pool/machines`.
- `paapeos pool show <id>`: one machine in full: what it lends the pool, its load sample, its runners and the limits each can enforce, its GPUs by device id and which are held, its labels and who set each (an operator's labels are the ones a profile may trust; `self.*` labels are what the machine says of itself), its incarnation and agent version. `--json`: `/api/v1/pool/machines/{id}`.
- `paapeos pool enroll [--ttl DURATION] [--note TEXT] [--server URL] [--machine ID] [--phone]`: creates a single-use enrolment token (with `--machine`, one that only enrols that machine again: it lost its credential, or a cluster node gets an agent), valid for `--ttl` (`30m`, `2h`; the server's `[pool] enrolment_ttl_seconds` otherwise, 15 minutes by default), and prints the one line to paste on the new machine:

  ```sh
  PAAPEOS_ENROLMENT_TOKEN=paapeos_enrol_... paapeos-agent join --url https://paapeos.example.org && paapeos-agent run
  ```

  The address is the one this command uses, or `--server` when the machine reaches the server at another (`--server http://192.0.2.10:8080`). It warns when that address is plain HTTP, and when this command trusts an extra CA (`--ca-cert`), which the machine needs too (`paapeos-agent join --ca <file>`). The token is shown once and never logged; the agent trades it for a credential of the machine's own. With `--phone` it shows a QR code and the address `<server>/pool/phone#<token>` instead of the line: the page a phone opens there gives the line for its terminal app ([use a phone](../how-to/use-a-phone-as-a-machine.md)). Give a longer `--ttl` when the app is not installed yet. `--json`: `{"token", "expires_at", "join", "phone"}`.
- `paapeos pool drain <id>`: the machine finishes what it runs and takes nothing new. `paapeos pool resume <id>` lets it take work again. Both print the machine; `--json` its view.
- `paapeos pool label <id> KEY=VALUE... KEY-...`: sets or removes operator labels; the others stay. The server refuses `self.*` keys, which only the machine sets.
- `paapeos pool remove <id> [--yes]`: removes the machine and revokes its credential. What it had reserved goes back to the queue, since it never ran; what it was running becomes uncertain and follows its lease, after which a task whose policy is `never` waits for an operator. The machine may join again with a new token. Asks `[y/N]` first, like `restart`; `--json` prints the machine and the attempts left uncertain.
- `paapeos pool bundles`: the input bundles the server keeps, the tar archives a task names with `--bundle`, with their size and whether one is half sent. `--json`: `/api/v1/pool/bundles`. `paapeos pool bundles add <file>` sends one in pieces and prints its digest; run it again to go on after an interruption. `paapeos pool bundles remove sha256:<hex> [--yes]` (`rm`) removes one that no unfinished task names, asking `[y/N]` first. The server's limits are `[pool] bundle_bytes`, `bundles_total_bytes` and `bundle_days` ([configuration](configuration.md)). A machine whose task names one that is not in its bundle directory downloads it.

### `paapeos tasks [list|run|show|logs|artifacts|cancel|retry]`

Tasks of the machine pool. A task says what it needs; it never names a machine. The scheduler places it on a machine that has the room, the architecture, the system, the GPUs, the labels and the runner it asks for, and that can enforce its limits when it asks for isolation. Step by step: [run a task](../how-to/run-a-task.md) and [build with the pool](../how-to/build-with-the-pool.md); how the scheduler decides: [the pool and its scheduler](../explanation/pool-and-scheduler.md).

- `paapeos tasks list [--active] [--limit N] [--before ID]` (`ls`): newest first (50), with the state, the current attempt and its machine, the profile, and why it waits. `--active` leaves out the ones that ended; `--before` reads the next page, and the last line says which id to give it. `--json`: `/api/v1/tasks`.
- `paapeos tasks run --profile NAME [options] -- PROGRAM [ARGS...]`: submits a task. What follows `--` runs as it is, with no shell. The profile is the operator's (`[pool.profiles.<name>]` on the server, or `PAAPEOS_PROFILE`), and says which programs or images may run and how big. The command checks the request the way the server will, so a mistake is a usage error (code 2) before anything is sent. Options:
  - what it needs: `--cpu 2` (or `0.5`, `1500m`; 1 by default), `--memory 4G` (512M), `--disk 10G`, `--timeout 30m` (1h), `--arch arm64`, `--os linux`, `--gpu N` with `--gpu-vendor` and `--gpu-memory`, `--label KEY=VALUE` (the machine must have it), `--prefer KEY=VALUE` (only breaks a tie, such as data locality), `--runner process|container|cluster|vm`, `--isolated` (only where its limits are enforced), `--no-network`;
  - what runs: `--image IMAGE` runs a container of the image instead of a process, and what follows `--` replaces the image's program; `--vm-image sha256:<digest>` runs what follows `--` in a virtual machine started from that image; `--workdir PATH`; `--env NAME=VALUE`; `--sensitive-env NAME` takes the value from this command's own environment, so it is not on the command line, and the server keeps it out of every read and redacts it from the output on a best-effort basis; `--secret NAME=SECRET` lets the machine fill the variable from a secret of its own, so the value never travels; `--bundle sha256:<digest>[#PATH]`, `--input-dir DIR[#PATH]` and `--git URL#COMMIT[#PATH]` are inputs the agent verifies before the task starts, and `#PATH` unpacks or checks out under that path of the scratch directory. `--input-dir` packs what the directory holds into a tar archive, with sorted names and fixed times, owners and modes (on Unix, whether a file can be run is kept), so the same content has the same digest; a link is sent as a link, never what it points to, and nothing is left out, hidden files included. It sends the archive if the server does not have it (a viewer's read, then the upload) and names it as a bundle; `#` cannot be part of the directory's name;
  - what happens if it fails: `--retry never|idempotent` (`never` by default: an attempt whose outcome is not known waits for an operator instead of running again), `--max-attempts N`, `--priority interactive|normal|batch`, `--idempotency-key KEY` (submitting again with the same key gives back the same task).

  It prints the task's id and state, and the commands that follow it. `--follow` (`-f`) prints its output until it ends, and exits with 0 only when it succeeded (6 otherwise). `--json` prints `{"task", "replayed"}`; with `--follow`, one JSON object per line: that, each chunk of output, and the task as it ended.

  ```sh
  paapeos tasks run --profile builds --cpu 4 --memory 8G --label trust=builds -- make release
  paapeos tasks run --profile web --image registry.example.org/team/tool:1 --gpu 1 -f -- serve --port 8080
  ```
- `paapeos tasks show <id>`: what it runs and needs, its policy, its current attempt, why it waits or why it ended, every attempt (machine, state, exit code, score), and what the scheduler thought of every machine at the last placement: the parts of each score (slack, spread, GPU, locality) or why the machine was left out. Sensitive values show as `[redacted]`. `--json`: `/api/v1/tasks/{id}`.
- `paapeos tasks logs <id> [--follow]`: its output, attempt by attempt, with the agent's own lines marked `[agent]`. The server keeps a bounded amount of it per task, and redacts the sensitive values it knows of on a best-effort basis; control characters are removed before printing. `--follow` (`-f`) waits for more until the task ends or waits for an operator, and exits like `tasks run --follow`. `--json`: `{"chunks", "next"}`, or, with `--follow`, one JSON object per chunk.
- `paapeos tasks artifacts <id> [GENERATION/NAME] [--out FILE]`: the files the task's attempts left ([ADR 29](../adr/0029-studio.md)), with their size and SHA-256; with a file, saves it (to its own name here, or `--out`).
- `paapeos tasks cancel <id> [--yes]`: cancels it; one that runs stops when its machine confirms. `paapeos tasks retry <id> [--yes]` runs again a task that waits for an operator, knowing that its last attempt may have done its work. Both ask `[y/N]` first; `--json` prints the task.

### `paapeos requests`

The requests of installed apps that wait for you: the app, what it asks and since when, and where it opens in the app. Nothing is approved here. `paapeos app requests` is the same. `--json` prints `GET /api/v1/apps/requests`.

### `paapeos app [list|show|requests|install|update|remove|enable|disable|screen|run|search]`

Installed apps ([apps over HTTP](api.md#apps), [the manifest](app-manifest.md)). Installing is off unless the server's configuration turns it on (`[app_platform] enabled = true`). Reading needs a viewer token; everything that changes an app, or runs one of its actions, needs an operator token, and the server audits it. A first walk through: [install your first app](../tutorials/install-an-app.md).

- `paapeos app list` (`ls`): every installed app: id, name, version, entry kind (`http`, `link`, `native`), section, enabled or disabled, health. `--json`: `/api/v1/apps/installed`.
- `paapeos app show <id>`: the app, what it was granted (what it reads, which actions, whether it notifies), every manifest it was installed with, and what it asks for, with each action's id and label: what may be granted with `app update`. `--json`: `/api/v1/apps/installed/{id}`.
- `paapeos app install (--endpoint URL | --manifest FILE) [--grant-read CAP]... [--grant-action ID]... [--grant-notify] [--grant-all] [--service ID] [--disabled] [--yes]`: an app served over HTTP is installed from its address, and the server reads the manifest the app serves; a link or native app from its manifest file. Nothing is granted unless named; `--grant-all` grants everything the manifest asks for. For an app served over HTTP it asks first: the app is installed disabled and granted nothing, its actions are listed with their labels beside what else it asks for, and after a yes exactly that is granted and the app enabled; a no removes it again. `--yes` skips the question and is needed with `--json` or without a terminal. Prints the app's secret once: give it to the app, which checks it on every call of the server. `--json`: `{"app", "secret"}`.
- `paapeos app update <id> [--manifest FILE] [--grant-...] [--set-grants]`: reads an HTTP app's manifest again (or takes the new file of a link or native app); a newer version replaces the installed one and keeps the grants it still asks for. With grants named (or `--set-grants` and none), the grants are replaced. After an update it names the actions left without a grant and prints the exact `paapeos app update` line that grants them; `--json` carries their ids as `ungranted`.
- `paapeos app remove <id> [--yes]`: removes the app and its manifests; asks `[y/N]` first. `paapeos app enable <id>` and `paapeos app disable <id>`: a disabled app is kept, but never contacted nor shown.
- `paapeos app screen <id> [widget]`: draws one widget from the blocks the app sends, after the server read them as untrusted data; without a widget, the app's first screen of its own.
- `paapeos app run <id> <action> [--param NAME=VALUE]... [--yes]`: runs an action the app was granted. A value is read as JSON when it can be (`5`, `true`, `"5"`), as text otherwise. Asks `[y/N]` first; exits with 6 unless the app says it succeeded.
- `paapeos app search <query>`: asks every app that offers search; the apps that could not answer are listed after the results.

A refusal names its kind, and for a manifest the field at fault: `refused (invalid): manifest field app.section is not a section of this installation`.

### `paapeos app [new|validate|check|index]`

Writing an app ([write an app from zero](../how-to/write-an-app-from-zero.md)). None of the four needs a paapeOS server or a token.

- `paapeos app new <dir> [--id ID] [--sdk-path PATH] [--bare] [--license Apache-2.0|none]`: starts an app's repository in a directory that does not exist or is empty ([ADR 67](../adr/0067-apps-live-in-repositories-of-their-own.md)): `Cargo.toml` (a workspace of its own, on `paapeos-app-sdk`), `paapeos-app.toml`, `src/main.rs` with one screen, `tests/manifest.rs`, `.gitignore`, `.gitattributes`, `rust-toolchain.toml`, `README.md`, `AGENTS.md`, `CHANGELOG.md`, `LICENSE`, `.github/workflows/ci.yml` and `release.yml`, `Dockerfile` and `deploy/compose.yaml` ([publish it](../how-to/publish-an-app-from-your-own-repository.md)). `--license none` writes no `LICENSE` and names no licence. `--bare` writes `Cargo.toml`, `paapeos-app.toml`, `src/main.rs` and `.gitignore` alone. The id is the directory's name unless `--id` gives one; the manifest is validated before anything is written. The SDK is this command's release from git (`tag = "v<version>"`), or the path given. `--json`: `{"id", "files"}`.
- `paapeos app validate [<dir or file>]`: reads `paapeos-app.toml` (in the directory, `.` by default, or the file given) and checks every rule of the manifest that does not depend on an installation. Exit code 6, with the field and the rule, when one is broken; the section must still exist where the app is installed. `--json`: the manifest as an app serves it.
- `paapeos app check <url> [--secret-file FILE] [--timeout SECONDS] [--person KEY] [--role ROLE] [--expect-buttons]`: asks a running app every route its manifest declares and reads each answer as the server would: the manifest without a secret, its health, that a call without the secret or with a wrong one is refused with 401, each widget's screen (known blocks, only the declared kinds, one block for the overview), its events (declared ids, a cursor, nothing sent twice after it) and its search (declared kinds, the limit). Actions are listed but never called. Without a secret (`--secret-file`, or `PAAPEOS_APP_SECRET`) only the routes that need none are asked. `--person` (any key you choose) and `--role` (`viewer`, `member`, `operator`; `member` when only the person is given) read the screens and the search as that person, with the headers the server sends; without them, as nobody. Each [button](app-manifest.md#buttons) the server would drop is named with the reason: one that is dropped for everybody (an undeclared action or argument, a value out of its bounds) fails the check, one that this person may not press is only said. So is each [form](app-manifest.md#forms): one whose widget does not list `form`, of a dangerous action, or that would ask for an object fails the check. The check takes every action as granted and knows no rule of `[access]`. It says when an action runs without a question and no screen read now has a button for its `undo`, which an app may offer only after a change. `--expect-buttons` fails when no button is left on any screen. One line per check, `✓`, `✗` or `·` (not run, or something to know); exit code 6 when one failed. `--json`: `{"checks": [{"name", "ok", "detail"}]}`, `ok` is `null` for a `·`.
- `paapeos app index [<dir or file>] --id ID --name NAME --base URL --out DIR [--previous FILE]`: writes the app's own index ([update index](update-index.md#making-the-index-of-your-own-app)): `DIR/index.json` and `DIR/app-<id>-<version>.toml`. `--base` is the `https` address the two will be served from; `--previous`, the index published before, whose other apps are kept; without it, a `DIR/index.json` that is already there is refused (exit code 2) and left as it was. Exit code 6, with the reason, when a server would refuse the result. `--json`: `{"app", "version", "files"}`.

### `paapeos sections [<id>] [--data]`

Every section of the navigation the caller may see, built-in and declared (`[[sections]]`), with its names, icon and order; then the caller's menu ([ADR 92](../adr/0092-one-place-each.md)): each place with its group, in the order they gave them, and whether it is on (`/api/v1/menu`; a server from before it says nothing of it); then the installed apps, with their names and sections. With an id, the section's screen: what it shows first when it shows a personal capability (finance...), then the apps placed in it and the widgets they put there; a section the caller does not see is not found, as for one that does not exist. `--json`: `/api/v1/sections`, or `/api/v1/sections/{id}/screen`. `--data` prints what a personal section shows as JSON (`/api/v1/sections/{id}/data`), amounts as exact decimal text. See [personal sections](../how-to/set-up-personal-sections.md).

### `paapeos events [--after N] [--limit N] [--follow]`

The event log, oldest first: health changes, actions that ran (refusals included), apps installed, updated, removed, enabled or disabled, tasks that finished, and apps' own events. `--follow` (`-f`) keeps printing them as they come. When the log's retention dropped events before they could be read, a line says how many. `--json`: one page of `/api/v1/events` per line.

### `paapeos open <json>`

Draws the screen of a place a screen leads to, as a phone or desktop app does (`POST /api/v1/ui/open`): the place as the screen's JSON has it, such as `'{"kind": "task", "task": 7}'` or `'{"kind": "task_form"}'`. It exits with 6 when the answer is a refusal (a form you may not use, a task that does not exist), after drawing it.

### `paapeos command <json> [--field NAME=VALUE]...`

Runs a command a screen carries, as a phone or desktop app does (`POST /api/v1/commands`): the command as the screen's JSON has it, and a form's fields by name. It draws the answer: the place now shown, or a screen (the form again with what is wrong, a result, a refusal). It exits with 6 when the command was not carried out. Mostly for trying a front end's calls by hand:

```sh
paapeos ui pool --json                                   # find a command in the screen
paapeos command '{"action": "create_enrolment"}' --field ttl=900 --field note=laptop
```

### `paapeos home [act]`

The smart home ([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)). Reading needs a viewer's token (or none in open mode); acting needs an operator's, and every attempt is audited.

- `paapeos home`: the state of the smart home, what needs attention (a lock that jammed, an alarm that went off, a device the server lost, a low battery), then every device by area, with what you may do on each. `--json` prints `GET /api/v1/home`.
- `paapeos home act <device> <action> [value] [--yes]`: `action` is `on`, `off`, `dim` (a value from 1 to 100), `set_temperature` (a value, in the thermostat's unit) or `run_scene`. Only devices `[home] allow` names. A lock, an alarm, a door, a gate, a garage door or a window is read-only unless `[home] allow` names its exact id, and then the command asks first (`--yes` confirms without asking). Exits with 6 when refused or failed.

### `paapeos games`

The game libraries ([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)): how many games on how many platforms, each platform with its games and size, and the newest games. `--json` prints `GET /api/v1/games`.

With a filter or a page, what each library finds instead ([ADR 50](../adr/0050-playing-games.md)): each title with its platform, its size and the address it is played at; with `--json`, `GET /api/v1/games/library`.

| Flag | Keeps |
|---|---|
| `--search TEXT` | Games the library finds by this text |
| `--platform SLUG` | One platform, by its short name, such as `snes` |
| `--favourites` | The favourites of the account that owns the library's token |
| `--playable` | What the library can play in a browser |
| `--offset GAMES` | Skips that many |
| `--limit GAMES` | That many a page: 30 without it, at most 60 |

```bash
paapeos games --search zelda --platform snes
paapeos games --playable --offset 30
```

`paapeos games play` lists the games of the gaming computers, each once, with the computer it would be played on now or why it cannot be; `--json` prints `GET /api/v1/games/play`. To play one, run the action: `paapeos actions run gaming_play game=NAME --wait` chooses the best computer and wakes it when it sleeps, and `computer=ID` names one. It opens no player: do that on the device.

`paapeos games computers` lists the gaming computers instead: off (nothing answers), free or busy, and the apps declared on each; `--json` prints `GET /api/v1/games/computers`. To wake one, or to stop waiting for it, run the action: `paapeos actions run gaming_wake computer=tower --wait` and `paapeos actions run gaming_wake_cancel computer=tower`. Stopping the wait does not withdraw a wake-up packet already sent. `paapeos actions run gaming_release computer=tower` ends what one streams, where [its password is configured](adapters.md#sunshine); add `confirm=true` when somebody else may be playing.

`paapeos games televisions` lists the televisions you may send a game to, with the id of each. Send one with `paapeos actions run games_send source=ID television=ID` and `game=N` of a library or `app=N` of a computer: the television asks on its screen first, and `--wait` prints what became of it.

`paapeos games` also lists the consoles behind a video converter ([adapter](adapters.md#gbs-control)), with the input to choose on the television. An operator chooses one and changes how it is drawn with actions: `paapeos actions run consoles_select converter=converter console=console-1`, `paapeos actions run consoles_set converter=converter setting=scanlines value=on` and `paapeos actions run consoles_restore converter=converter`. The last two ask first, since the picture changes for whoever is watching; `--yes` skips the question.

### `paapeos packages [list|show|use]`

The repositories of container images and packages ([ADR 91](../adr/0091-packages-and-images.md)), as each was last read.

- `paapeos packages` (or `list`): how much room they take, each repository, and what takes most room. `--json` prints `GET /api/v1/packages`.
- `paapeos packages show <repository> [kind:name]`: what one repository holds, or one thing of it with its versions. `--json` prints the repository.
- `paapeos packages use <repository> [kind:name]`: the exact lines a device uses it with, for each system.

Ask for a reading now with `paapeos actions run packages_read`.

### `paapeos projects [list|show]`

How the work on your repositories is going ([ADR 37](../adr/0037-projects.md), [reference](projects.md)), read from the code hosts; nothing is changed there.

- `paapeos projects` (or `list`): one sentence, what waits for you, then one line per project, such as `0.12: 3 of 8 done, 1 waiting for you`. `--json` prints `GET /api/v1/projects`.
- `paapeos projects show <service/owner/name>`: one project in detail: what waits for you, its roadmap, what is in progress with the pull request or branch behind it, what is to do, its pull requests with the state of their checks, its releases, and what was not read. `--json` prints `GET /api/v1/projects/{service}/{owner}/{name}`.

### `paapeos study [new|add|update-card|cards|due|review|answer|delete-deck|delete-card]`

Your own study decks ([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)), kept in paapeOS's database and scheduled with SM-2 (the algorithm is documented in `paapeos_core::study`). Nobody else's are ever shown. Needs your own token or `paapeos login`.

- `paapeos study`: how many cards are due, then each deck with its cards, due, new and next review, and its id.
- `paapeos study new <name>`, `paapeos study add <deck> --front TEXT --back TEXT`: make a deck, add a card.
- `paapeos study update-card <card> --front TEXT --back TEXT`: change a card's question and answer, keeping its review schedule and history (`edit-card` is accepted too).
- `paapeos study cards <deck>`, `paapeos study due <deck>`: every card with its answer; the questions due now.
- `paapeos study review <deck>`: in a terminal, each due card's question, Enter or Space for the answer, then `1` again, `2` hard, `3` good or `4` easy (`q` stops); it says when the card comes back.
- `paapeos study answer <card> <grade>`: the same for one card, for scripts.
- `paapeos study delete-deck <deck> [--yes]`, `paapeos study delete-card <card> [--yes]`: remove; ask first.

### `paapeos updates [list|show|runs|programs|keep|forget|scan|apply|postpone|skip|pin|unpin|restore|auto|schedule|resume|index|install]`

Updates of the lab ([ADR 34](../adr/0034-updates.md)): what is installed, what newer version each item could take, the known vulnerabilities (and whether they were checked at all), and when each update is applied. Reading needs a viewer; every action is an operator's, runs through the action catalog and is audited.

- `paapeos updates`: one sentence, then what is available and when, then everything installed. `--json` (or `paapeos updates list --json`) gives the whole answer of `GET /api/v1/updates`.
- `paapeos updates show <item>`: one item in detail; `<item>` is `kind:source/scope/name[/part]`, such as `image:cluster/web/site/app`.
- `paapeos updates runs [--item <item>]`: what was applied, put back, proposed or not started, newest first.
- `paapeos updates programs`: the programs the server keeps for the network's devices, each with its version, its index and the address of each file ([how to](../how-to/offer-programs-to-devices.md)).
- `paapeos updates keep <index> <key>`: download a program of an index, check it, and offer it from the server, such as `paapeos updates keep paapeos android`. It answers when the download ends. Needs `[state] path`.
- `paapeos updates forget <key> [--yes]`: stop keeping one and remove its files; asks first.
- `paapeos updates scan`: look now, with the sources `[updates.sources]` turns on.
- `paapeos updates apply <item> [--yes]`, `paapeos updates restore <item> [--yes]`: update now, or return to the version before the last update; ask first. Need `[updates] apply`.
- `paapeos updates postpone <item> [--days N]`, `skip <item>`, `pin <item>`, `unpin <item>`, `auto <item> on|off|rules`: a person's choices about one item.
- `paapeos updates schedule [--week N] [--weekday sun] [--start HH:MM] [--hours N] [--night-start HH:MM] [--night-end HH:MM]`: the monthly window and the quiet nights, in UTC.
- `paapeos updates resume`: apply again after a failure stopped updates.
- `paapeos updates index add <address>`, `paapeos updates index remove <id> [--yes]`: start and stop looking at an index of apps and programs somebody else publishes, which is not signed ([install apps from an index](../how-to/install-apps-from-an-index.md)). Removing asks first. `paapeos updates` lists the indexes and what each offers.
- `paapeos updates install <index> <key> [--endpoint URL] [--service ID] [--yes]`: installs an app an index lists, granting it nothing; asks first. `--endpoint` is where an app served over HTTP runs, `--service` the service a native app talks to. Prints the app's secret once.

### `paapeos messages [show|read|reply]`

Your own messages ([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)): the inboxes whose `options.person` is your name. Nobody else's are ever shown, whatever their role. Needs your own token or `paapeos login`.

- `paapeos messages`: how much is unread, then each inbox's conversations, with the newest message and the conversation's id. An end-to-end encrypted conversation says so: paapeOS does not decrypt.
- `paapeos messages show <inbox> <conversation>`: its newest messages, oldest first.
- `paapeos messages read <inbox> <conversation> [--message ID]`: marks it read, up to that message or its newest.
- `paapeos messages reply <inbox> <conversation> (--text TEXT | --text-file FILE) [--yes]`: sends as you; asks first. Refused in an encrypted conversation.

### `paapeos files [ls|find|get|put|uploads|mkdir|rename|mv|cp|stop|rm|trash|restore|erase|recent|thumb]`

Your folders and the ones shared with you ([ADR 36](../adr/0036-files.md)): the sources whose `options.person` is your name or whose `options.readers` names you. Nobody else's are ever shown, operators included, and someone else's answers exactly as one that does not exist. Needs your own token or `paapeos login`. The terminal interface shows your roots as the **files** tab. `--json` prints the data as the server sent it.

- `paapeos files` or `paapeos files ls`: your roots, yours first, then the shared ones; a source that did not answer says so.
- `paapeos files ls <source>[:<path>] [--offset N]`: one page of a folder (100 entries), folders first: a name, an icon and when it changed. Names with a line break or other control characters are shown escaped.
- `paapeos files find <text>`: files and folders whose name contains the text, case ignored, within the server's limits of depth, entries, results and time; it says when it stopped early.
- `paapeos files get <source>:<path>... [-o FILE|-] [--force] [--zip]` (also `download`): downloads one file, a piece at a time, to its own name in this folder, to `FILE`, or to the standard output with `-`. With several places or a folder, each file is saved one at a time in `--output` (the current folder by default), keeping its path from the source. With `--zip`, the chosen files and folders are streamed as one zip to `--output` (or `files.zip` in this folder), written whole or not at all. An existing file is never overwritten without `--force`, a name that starts with a dot needs `-o`, and a download the server cut is removed, never left as if it were whole. `--offset BYTES` and `--length BYTES` download only a part of one file.

What changes something ([ADR 93](../adr/0093-writing-files.md)) needs the source's `writers` to let you do it ([who writes](adapters.md#who-writes)); otherwise the command says which option would. Nothing is replaced unless you say so: `--if-exists keep-both` takes the next free name, `--if-exists replace` sends what is there to the trash.

- `paapeos files put <file> <source>:<path> [--if-exists refuse|keep-both|replace] [--resume]`: sends a file in parts; a place that ends in `/` keeps the file's name. After a connection that fell it goes on by itself, and with `--resume` after the command was stopped. The file has its name there only once whole.
- `paapeos files uploads <source> [--cancel ID]`: your uploads that did not end; drops one.
- `paapeos files mkdir <source>:<path>`, `paapeos files rename <source>:<path> <name> [--if-exists ...]`: make a folder, give another name.
- `paapeos files mv <source>:<path> <source>[:<folder>] [--if-exists ...]`, `paapeos files cp ...`: into another folder, of any source, a folder with all it holds. They say how far a copy got and wait for its end; a move to another source leaves the original in its trash.
- `paapeos files stop <operation>`: stops a copy, by the operation it printed.
- `paapeos files rm <source>:<path> [--yes]`: to the trash, where it stays 30 days; asks first.
- `paapeos files trash <source> [--offset N]`: what the trash holds, the newest first: its id, when, by whom and where it was.
- `paapeos files restore <source> <id> [--if-exists ...]`: back to where it was.
- `paapeos files erase <source> [<id>] [--yes]`: erases one thing of the trash for good, or all of it; asks first.
- `paapeos files recent [--limit N]`: what you last did with your files through paapeOS.
- `paapeos files thumb <source>:<path> -o FILE [--size PIXELS]`: saves a small picture of a picture.

### `paapeos comms [channels|outbox|send|test|retry|routes]`

The communications layer ([ADR 18](../adr/0018-communications.md)). Reading needs a viewer's token (or none in open mode); sending needs an operator's, and every send is audited.

- `paapeos comms` or `paapeos comms channels`: each channel with its adapter, its target (never a secret) and how many attempts delivered, were deferred or failed, with the last outcome.
- `paapeos comms outbox [--state STATE] [--before ID] [--limit N]`: deliveries, newest first. `STATE` is `pending`, `batched`, `sending`, `delivered`, `uncertain`, `dead` or `merged`. Subjects are shown only to operators.
- `paapeos comms send --to <user|address> --subject TEXT (--text TEXT | --text-file FILE) [--kind KIND] [--priority PRIORITY] [--html-file FILE] [--dedup-key KEY] [--yes]`: a message routed by the server's `[comms]` routes. `KIND` is `alert`, `notice` (the default), `transactional` or `digest`; `PRIORITY` is `low`, `normal` (the default), `high` or `urgent`. Asks first.
- `paapeos comms test <channel> [--to <user|address>]`: a test message through one channel, whatever the routes say; to you when `--to` is absent.
- `paapeos comms retry <id> [--yes]`: sends again a delivery that is `dead` or `uncertain`. An uncertain one may have gone already, so it may arrive twice; asks first.

#### `paapeos comms routes [set|remove]`

Which messages go to which channel, the same as Settings, Communications ([ADR 30](../adr/0030-settings.md)). The list needs a viewer's token; a change needs an operator's. It applies at once, is kept in Settings, History, and leaves the configuration file as it is. Channels and their credentials are set in the file.

- `paapeos comms routes`: the routes, numbered from 1, and the configured channels.
- `paapeos comms routes set --channel NAME [--channel NAME]... [--index N] [--kind KIND]... [--min-priority PRIORITY] [--digest] [--test] [--version N]`: adds a route, or with `--index` replaces that one whole: no `--kind` means every kind, no `--min-priority` means `low`. `--test` checks and changes nothing.
- `paapeos comms routes remove <N> [--yes] [--version N]`: removes one route; asks first.

### `paapeos studio [photos|thumbnail|images|generate|image|videos|video|games|build]`

The Studio, where a person creates things with the lab's machines ([ADR 29](../adr/0029-studio.md)). `paapeos studio` alone shows what each part holds; the terminal interface has it as the **studio** tab. `--json` prints the data as the server sent it.

- `paapeos studio photos [--search TEXT]`: your own photo libraries: how many photos and videos, the newest, the albums; with `--search`, what matches. Only yours: a library is shown only to the person its service names, never to anyone else, operators included.
- `paapeos studio thumbnail <service> <id> --out FILE`: writes the thumbnail of one of your own photos to `FILE`.
- `paapeos studio images`: the image generators, what they are making, their jobs and the workflows the operator offers, with the parameters each takes.
- `paapeos studio generate <workflow> --prompt TEXT [--negative TEXT] [--seed N] [--width PX] [--height PX] [--steps N] [--model NAME]`: runs a workflow; only the parameters its slots take are accepted. Operator token only, audited without the prompt. paapeOS adds no content filter.
- `paapeos studio image <service> <job> [--index N] [--out FILE]`: where a job stands; with `--out`, writes its image `N` (from 0).
- `paapeos studio videos`: the video presets the operator declared, and the newest jobs with their state, progress, who started them and the files they left.
- `paapeos studio video <preset> --bundle SHA256 --file PATH [--start S --end S | --at S]`: applies a preset to a file of a bundle of the pool (times in seconds, for a cut or a thumbnail). A task of the machine pool, placed by the scheduler: operator token only, audited. Its output with `paapeos tasks logs`, its result with `paapeos tasks artifacts`.
- `paapeos studio games`: the game projects the operator declared, each with its engine, its exports and its newest builds: who started each, how it stands and the files it left.
- `paapeos studio build <project> --export NAME --commit SHA`: builds a project at a commit (its full id, `git rev-parse HEAD`) with one of the exports it lists. A task of the machine pool: operator token only, audited. Its log with `paapeos tasks logs`, its build with `paapeos tasks artifacts`.

### `paapeos net [filter|queries|pause|resume|add-record|remove-record|allow|block|unlist|access|enrol|revoke|firewall]`

The network services of the lab ([ADR 28](../adr/0028-network-services.md)). `SOURCE` and `ID` are a service's id from `[[services]]`. Reading needs a viewer's token (or none in open mode); every action needs an operator's, asks first (`--yes` skips the question), is audited and limited like a restart.

- `paapeos net filter <id>`: one DNS filter: whether it blocks, its counts, the names it blocks most, its local records, its allow and block lists and its DHCP leases.
- `paapeos net queries <id> [--limit N]`: what each device asked for. Operators only, and only when the server has `[network] query_log = true`; the read is audited. Off by default.
- `paapeos net pause <source> <minutes>` and `paapeos net resume <source>`: stop blocking for 1 to 1440 minutes (it comes back by itself), or block again now.
- `paapeos net add-record <source> <name> <address>` and `paapeos net remove-record <source> <name> <address>`: a name the filter answers with an address of the lab.
- `paapeos net allow <source> <name>`, `paapeos net block <source> <name>` and `paapeos net unlist <source> <name>`: a name never blocked, always blocked, or back to what the lists say.
- `paapeos net access <id>`: a way in from outside: whether it can work from outside (and why not: a private address, carrier-grade NAT...) and its devices with their peer ids.
- `paapeos net enrol <source> <device>`: lets a new device in. Refused unless the server has `[network] remote_access = true`. Prints the device's configuration (a WireGuard file, or a `tailscale up` command with a single-use key) once; paapeOS keeps no copy, so save it or scan it then. The web page shows the same as a QR code.
- `paapeos net revoke <source> <peer>`: takes a device out. Always allowed.
- `paapeos net firewall <id>`: a firewall, read only: what is open to the outside, its certificates and its rules. paapeOS changes no firewall.

### `paapeos security [show|declare|apply]`

Who may reach each service, and the server's certificates ([ADR 33](../adr/0033-certificates-and-reach.md)). Alone: one sentence, what to look at with the correction next to it, what is not known, and every service with its declared and seen reach.

- `paapeos security show <id>`: one service: declared and seen reach, the routes that lead to it (sign-in in front, allow-list, whether the proxy sees the client's address), each finding with what to do.
- `paapeos security declare <id> <house|vpn|internet> [--reason TEXT] [--days N]`: says how far it may be reached. Operators. Opening beyond the local network asks first (`--yes` skips the question), needs `--reason` and sign-in seen in front of the service, and is recorded with your name; `--days` ends it. It changes no network.
- `paapeos security apply <id> [--reach R]`: shows the exact change first (the objects as they are and as they would be), asks, writes it, checks that the service and paapeOS still answer, and undoes it by itself when one does not. Off unless the server has `[exposure] apply = true`; refused when the proxy in front does not see the client's own address.

### `paapeos trust [status|install|remove]`

The server's certificate authority in this machine's store: Debian, Ubuntu and Alpine (`/usr/local/share/ca-certificates`), Fedora and RHEL (`/etc/pki/ca-trust/source/anchors`), Arch (`/etc/ca-certificates/trust-source/anchors`), openSUSE (`/usr/share/pki/trust/anchors`), the macOS System keychain, the Windows Root store. A system with none of them says so. Installing and removing need an administrator (`sudo`, or a terminal run as administrator).

The certificate comes from the public `GET /api/v1/trust`; a server this machine cannot check yet is asked all the same, with no credential. It is installed only when its SHA-256 fingerprint matches the one the server gives and, when you are signed in and the connection can be checked without this authority, the one your session gives. The fingerprint is then shown: compare it with what a device you already trust shows (Settings, Certificates), or give it with `--fingerprint`.

- `paapeos trust status`: the fingerprint, the store, and whether it is installed.
- `paapeos trust install [--dry-run] [--fingerprint FP] [--yes]`: `--dry-run` prints every step and does nothing; a step that fails undoes the files already written. `--yes` needs `--fingerprint`. When the configuration file names this server, its `ca_cert` is set too: this command does not read the system's store.
- `paapeos trust remove [--dry-run] [--yes]`: takes it out again.

### `paapeos notifications [list|read|not-me|clear|subscriptions|subscribe]`

Your own notifications: the events of the topics you subscribed to, what became of the films and series you asked for, and what an app told you alone, once you said yes to it. Nobody is subscribed to anything until they choose.

- `paapeos notifications` or `paapeos notifications list [--unread]`: newest first, with how many are unread. A notice of a new access offers **Not me** on a line of its own, with the id of the approval.
- `paapeos notifications read [<id>]`: marks one read, or every one.
- `paapeos notifications not-me <id> [--yes]`: ends the access of a device approval, and what came from it. Asks first; the server answers it only for a browser session of a person.
- `paapeos notifications clear [<group>]`: removes your notifications of one group (`asking`, `access`, `account`, `upkeep`, `services`, `network`, `tasks`, `media`, `messages`, `app_news`, `apps`, `actions`, `other`), or every one. What happened stays in the event log.
- `paapeos notifications subscriptions`: your topics.
- `paapeos notifications subscribe [<topic>...]`: subscribes to exactly these: `health`, `actions`, `apps`, `tasks`, `attention`, `media`, or `app:<id>` for an app's own events (delivered only while the app is enabled, was granted `notify`, and declares the event `opt_in`), or `mine:<id>` for [what an app tells you alone](app-manifest.md#a-notice-for-one-user). None subscribes to nothing. A topic whose events you could not read is refused by name.

### `paapeos ui <module>`

Any module's screen by its name (`overview`, `apps`, `media`, `code`, `agents`, `machines`, `storage`, `addresses`, `network`, `security`, `alerts`, `ml`, `vault`, `tools`; the old words `infra`, `dns`, `networking`, `monitoring` and `services` still answer). `--json` prints the screen's blocks as the server sent them (`/api/v1/ui/{module}`), translated into `--lang`: what a new front end draws.

### `paapeos report [--note TEXT] [--yes] [--discard]`

Shows the reports of failures that wait on this computer, with everything each one holds, and sends them to your own server once you say yes ([how to](../how-to/read-reports.md)). At most two wait: the last failure of a command or of `paapeos tui` that was not a refusal, and where `paapeos tui` ended by itself. `--note` adds a line of yours, `--yes` sends without asking (without it, a script gets exit code 2 and nothing is sent), and `--discard` throws away what waits. `--json` lists what waits; with `--yes`, the id and key of each one sent. One the server does not take still waits.

### `paapeos tui [--interval SECONDS] [--mouse] [--module MODULE]`

The interactive terminal interface: one figure a screen, with the list one key behind it (`Tab`). It opens on the overview, where `0` to `9` open an area, `/` searches and `?` shows every key. The Pool tab (`--module pool`) shows the machines with their CPU and memory meters and the newest tasks; `Enter` on a machine or a task opens it (a task with the end of its output), `Esc` or `Backspace` comes back. It only reads the pool: every change is a `paapeos pool` or `paapeos tasks` command. It refreshes the open module every `--interval` seconds (15; or `refresh_seconds`) without blocking the keys. `--mouse` (or `mouse = true`) lets a click open an area or choose a line, and the wheel scroll. `motion = false` in the configuration stops what moves ([reference](terminal-theme.md#motion)). It refuses to start when `TERM=dumb` or the input or output is not a terminal, and suggests `paapeos ui <module>`. See [the terminal interface design](../explanation/tui-design.md) for its keys and rules.

The theme is the one `paapeos theme` has in use; `t` opens the list of themes, which shows each one as you move, keeps it with `Enter` and goes back with `Esc`.

### `paapeos theme [list|use|add|remove]`

Colour themes of the terminal interface, and of the whole terminal when [`paapeos shell`](#paapeos-shell-showinstalluninstallsetaliasinit) is installed. Needs no server.

- `paapeos theme` or `paapeos theme list`: every theme with its colours, and `▸` at the one in use. `--json` gives `name`, `own`, `current`, `accent` and `background`.
- `paapeos theme use <name>`: keeps it as `theme` in the configuration. `paapeos` is the look without a theme.
- `paapeos theme add <url|file> [--name NAME]`: from a repository on GitHub, the HTTPS address of a `colors.toml`, or a file. Only colours are read from it (64 KiB at most). It is kept in `themes/` beside the configuration, and wins over a built-in theme of the same name.
- `paapeos theme remove <name>`: one you added.

The format is in [the theme reference](terminal-theme.md).

### `paapeos shell [show|install|uninstall|set|alias|init]`

Your own bash or zsh, set up by settings. Needs no server. See [make the terminal yours](../how-to/make-the-terminal-yours.md).

- `paapeos shell` or `paapeos shell show`: the settings.
- `paapeos shell install [bash|zsh]` and `uninstall`: one marked block at the end of `.bashrc` or `.zshrc`, and nothing else.
- `paapeos shell set <key> <value>`: `prompt` (`paapeos`, `starship`, `none`), `tools`, `keys` or `palette` (`on`, `off`). They are kept under `[shell]`.
- `paapeos shell alias <name> [command]`: a short name; without a command, forgets it.
- `paapeos shell init <bash|zsh>`: prints what the shell evaluates.

### `paapeos tv pack [--module <file|dir>] [--yes] [--server URL] [--ca-certificate PEM] [--probe-media URL] [--probe-app ID] [--stream-app ID] [--lang LANGUAGE] [--name NAME]`

Makes the web package (`.wgt`) of the television application
([ADR 38](../adr/0038-television-client-on-tizen.md)), without a server.
`paapeos tv pack-android [--module <file|dir>] [--yes] [--server URL] [--probe-media URL]
[--probe-app ID] [--stream-app ID] [--lang LANGUAGE] [--name NAME] [--package-id ID]
[--sdk DIR] [--keystore FILE --key-alias ALIAS | --unsigned]`
makes the Android TV application (`.apk`) instead
([ADR 46](../adr/0046-television-client-on-android-tv.md)): the same page
and module in a WebView host with a leanback entry, compiled, dexed and
signed with the Android SDK's build tools and a JDK; with no `--keystore`
a generated debug one signs it, and with one its password comes from
`PAAPEOS_ANDROID_KEYSTORE_PASSWORD`:

```sh
paapeos tv pack --module dist --out paapeos-tv.wgt \
    --server https://paapeos.example.org \
    --probe-media https://media.example.org/film.mkv --probe-app org.example.player
```

`--module` is the module file of a release, `paapeos-tv-module-<version>.zip`,
or the directory `wasm-bindgen` wrote the module into. Without it the command
asks, then downloads the file of its own version and uses it only when the
release's `SHA256SUMS` is signed by the project's release workflow and lists
it; `--yes` does not ask, and is needed where there is no terminal. `--app`
is the directory of the page, the manifest and the style sheet: the module
file's own, or `crates/paapeos-tv/app` for a directory. Without `--server` the
television asks for the address when it starts. The server's address and what the diagnosis page tries are
written into the package's copy of the page, and the manifest lets the
application reach those origins and no other. `--stream-app` is the id of the
application this television plays a gaming computer's stream with
([the games](../how-to/try-the-tv-prototype.md#games)). `--lang` is the language
the application speaks (`en`, `es` or `pt`, also taken from `PAAPEOS_LANG`;
without either, the television's own),
and `--name` what the television is called, such as the room it is in: it asks
for approval under that name, else under its model. `--package-id` sets the
television's name for it (ten letters or digits). The same files give the
same bytes. Sign the package in place with `paapeos tv sign --profile NAME FILE`,
then install it on the selected connected television with
`paapeos tv install --serial SERIAL FILE`. Both use the Tizen Studio CLI,
which can be selected with `--tizen FILE`. See
[put paapeOS on a television](../how-to/try-the-tv-prototype.md).
`paapeos tv deploy --tv IP FILE [--apps2samsung FILE]` signs and installs
through an existing Apps2Samsung CLI setup. It accepts `--partner`,
`--samsung-cert` and `--launch` for the selected profile and launch behavior.
`pack-android` takes the same settings (with `--package-id` for the
application id, `--android` for the host sources, `--sdk` for the SDK
root) and signs what it makes, unless `--unsigned`.

### `paapeos completions <shell>`

Prints a completion script for `bash`, `zsh`, `fish`, `powershell` or `elvish`:

```sh
paapeos completions bash > ~/.local/share/bash-completion/completions/paapeos
paapeos completions zsh > "${fpath[1]}/_paapeos"
paapeos completions fish > ~/.config/fish/completions/paapeos.fish
paapeos completions powershell >> $PROFILE
```

### `paapeos man <dir>`

Writes the manual pages into a directory, one per command
(`paapeos.1`, `paapeos-pool-enroll.1`). The Debian package installs them:
`man paapeos`. `paaped man <dir>` and `paapeos-agent man <dir>` do the same.

## The server's own command

`paaped` is the server's program; [installing](install.md) and
[the configuration](configuration.md) say how it runs. Three of its commands
are for people.

### `paaped password --user NAME`

Chooses the password of a user from the server itself, for who has none yet or
forgot it ([ADR 89](../adr/0089-a-name-and-a-password.md)). Run it on the
server, as the account the server runs as or as root. At a terminal it asks for
the password twice and shows neither; otherwise the password is the first line
of its input, never an argument:

```sh
printf '%s\n' "$NEW_PASSWORD" | paaped password --user ana
```

It is recorded as `password.set` by `server`. Exit code `0` when it was saved,
`1` when it was not: no such user, a password that is too short, too long or too
common, or no server running here.

### `paaped second-factor --user NAME --off`

Turns off the two-step verification of a user from the server itself, for who
lost both the telephone and the recovery codes
([ADR 90](../adr/0090-a-second-factor.md)). The user then signs in with the
password alone, and is told of it. Run it on the server, as the account the
server runs as or as root:

```sh
paaped second-factor --user ana --off
```

It is recorded as `second_factor.off` by `server`. Exit code `0` when it is off,
also when it was off before; `1` for no such user, or no server running here. Only
the user turns it on, at `/second-factor`, in a browser or in the application.

### `paaped approve [CODE] [--user NAME]`

Lets a device in from the server itself: the first administrator of a new
server, or a user when no device is signed in to approve
([how to](../how-to/sign-in-for-the-first-time.md), [ADR 86](../adr/0086-signing-in-without-a-token.md)).
Run it where the server runs, as the server's account or as root. It reads the
server's configuration (`--config`, `PAAPEOS_CONFIG`) and speaks only to the
server on this machine.

In a terminal it shows at most three requests, the newest first, each with the
device, its origin and since when, and asks for the verification code that the
device shows. With nothing waiting it waits five minutes for a request. **There
is one try**: a code that matches none ends every request it listed.

- On a new server the device becomes administrator, and its page asks for
  the name.
- On a server with users it asks which user the device belongs to, or takes
  `--user`. The role is the user's own.

Without a terminal it neither waits nor asks: give the code
(`paaped approve 47 --user ana`).

| Exit code | Meaning |
|---|---|
| 0 | the device was let in |
| 1 | it was not: a wrong code, no server, no key it may read, no `[state] path` |
| 2 | something is missing: no code, no user, nothing waits |

Every approval is audited as `device.approve_local` and told to every
administrator. Undo it under **Settings**, **Devices**.

## See also

- [Parity](cli-tui-parity.md): which command reaches each route of the server.
- [HTTP API](api.md) and [MCP](mcp.md): the routes, tokens and tools.
