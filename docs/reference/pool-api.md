# Machine pool API reference

Every route of the machine pool and its tasks, with what each takes and
gives back. The bodies are the types of `paapeos_core::api::pool` and
`paapeos_core::pool` (their rustdoc has every field). A test
(`crates/paapeos-web/tests/pool_api_reference.rs`) keeps this page in step
with the server: a pool route added, removed or given another access rule
fails the build until it is listed here, and every example body marked
below is parsed as the type it claims to be.

What the pool is and how its scheduler decides:
[the pool and its scheduler](../explanation/pool-and-scheduler.md). The
rest of the API, authentication and the route catalog: [HTTP API](api.md).
The same operations from the command line: `paapeos pool` and
`paapeos tasks` ([command line](cli.md)); for AI agents, the read-only MCP
tools `pool_machines` and `tasks` ([MCP](mcp.md)).

## Switching it on

The pool is off unless `[pool] enabled = true`
([configuration](configuration.md#pool)), which needs `[auth] mode =
"token"`. While it is off, `GET /api/v1/pool/machines` and
`GET /api/v1/tasks` answer `{"enabled": false, ...}` with nothing in them,
and every other route below refuses with the kind `disabled`.

## Who calls what

| Caller | Credential | May |
|---|---|---|
| A viewer | an API token or a session of role `viewer` | read machines, tasks, attempts and output, always redacted |
| An operator | an API token or a session of role `operator` | also create enrolment tokens, submit, cancel and retry tasks, and drain, label and remove machines; every one is audited, accepted or refused |
| A machine | its own credential (`paapeos_machine_...`), role `machine` | only the `machine` routes, and only about itself and its current attempts |
| Anyone | a single-use enrolment token (`paapeos_enrol_...`) in the body | join, once |

Every credential goes in `Authorization: Bearer <token>`. A browser
session that calls an operator's route must also send its CSRF token in
`X-CSRF-Token`, from the same origin. A machine's credential reaches no
other route of the server, and a person's token reaches no `machine` route.

## Routes

| Method | Path | Kind | Access | What |
|---|---|---|---|---|
| `POST` | `/api/v1/pool/enrolments` | api | act | Create a single-use enrolment token (operator) |
| `GET` | `/api/v1/pool/machines` | api | read | Every machine: what it is, connectivity, load, free capacity |
| `GET` | `/api/v1/pool/machines/{id}` | api | read | One machine |
| `DELETE` | `/api/v1/pool/machines/{id}` | api | act | Remove a machine and revoke its credential (operator) |
| `POST` | `/api/v1/pool/machines/{id}/drain` | api | act | Drain a machine, or let it take work again (operator) |
| `PUT` | `/api/v1/pool/machines/{id}/labels` | api | act | Replace a machine's operator labels (operator) |
| `POST` | `/api/v1/tasks` | api | act | Submit a task (operator) |
| `GET` | `/api/v1/tasks` | api | read | Tasks, newest first |
| `GET` | `/api/v1/tasks/{id}` | api | read | One task, its attempts and the scheduler's verdicts |
| `GET` | `/api/v1/tasks/{id}/logs` | api | read | A task's output |
| `GET` | `/api/v1/tasks/{id}/artifacts` | api | read | The files a task's attempts left |
| `GET` | `/api/v1/tasks/{id}/artifacts/{generation}/{*name}` | api | read | One complete artifact, as a download |
| `POST` | `/api/v1/tasks/{id}/cancel` | api | act | Cancel a task (operator) |
| `POST` | `/api/v1/tasks/{id}/retry` | api | act | Run again a task that waits for an operator (operator) |
| `PUT` | `/api/v1/pool/bundles/{digest}` | api | act | A piece of an input bundle (operator) |
| `GET` | `/api/v1/pool/bundles` | api | read | The input bundles the server keeps |
| `DELETE` | `/api/v1/pool/bundles/{digest}` | api | act | Remove an input bundle (operator) |
| `POST` | `/api/v1/pool/join` | api | public | Trade an enrolment token for the machine's credential |
| `POST` | `/api/v1/pool/session` | api | machine | The agent started: a new incarnation |
| `POST` | `/api/v1/pool/heartbeat` | api | machine | Load and held attempts; renews leases |
| `POST` | `/api/v1/pool/work` | api | machine | Long poll for an attempt to run |
| `POST` | `/api/v1/pool/attempts/start` | api | machine | Ask to start the attempt fetched |
| `POST` | `/api/v1/pool/attempts/logs` | api | machine | Output of the current attempt |
| `PUT` | `/api/v1/pool/attempts/artifacts` | api | machine | A piece of an artifact of the current attempt |
| `GET` | `/api/v1/pool/attempts/bundles/{digest}` | api | machine | An input bundle of the current attempt |
| `POST` | `/api/v1/pool/attempts/report` | api | machine | How the current attempt ended |

**Access**: `read` needs a viewer's or an operator's token; `act` needs a
token, and the use case then checks for the operator's role and audits;
`machine` needs a machine's credential; `public` needs nothing but what is
in the body.

The pool's web pages (`/pool`, `/pool/enrol`, `/pool/tasks/new`,
`/pool/tasks/{id}`) are in the [HTTP API](api.md#pages-html-for-people)
reference; their forms go through `POST /actions/command`, which calls the
same use cases.

## Refusals

A refused call answers with the status below and
`{"error", "kind", "message"}`, where `error` repeats the message for
clients that only read that. Clients act on `kind`, never on the message.

```json
{"error": "the attempt is not the task's current one", "kind": "not_current", "message": "the attempt is not the task's current one"}
```

| Kind | Status | Meaning | What a client does |
|---|---|---|---|
| `disabled` | 404 | the pool is off | nothing; tell the operator |
| `invalid` | 400 | the body or a parameter breaks a rule | fix the request |
| `policy` | 403 | not an operator, or the task's profile does not allow it | ask an operator, or change the profile |
| `enrolment` | 403 | the enrolment token is unknown, used or expired (which of them is not said) | ask for a new token |
| `not_current` | 409 | the attempt is not the task's current one on this machine | an agent kills and forgets it |
| `old_incarnation` | 409 | the call comes from an older start of the agent | an agent opens a new session |
| `state` | 409 | the task or attempt is not in a state that allows it | read it again |
| `conflict` | 409 | the records changed meanwhile, or an idempotency key was used for another request | try again, or choose another key |
| `not_found` | 404 | no such machine or task | nothing |

`401` means no credential or one the server does not know (a removed
machine's, for one: its agent exits with code 3). `403` without a pool
body means the credential is of the wrong kind for the route. `503` means
the pool's store or the audit log could not be used: nothing changed.

## Operators

### `POST /api/v1/pool/enrolments`

Creates a single-use enrolment token. `ttl_seconds` is 60 to 604800, the
server's `[pool] enrolment_ttl_seconds` (900) when not given; `note` is
for people and goes to the audit log. `machine`, when given, makes it to
enrol that machine again (it lost its credential, or a cluster node gets an
agent): only that machine's identity may use it. Without it, the token only
adds new machines.

<!-- body: CreateEnrolment -->
```json
{"ttl_seconds": 1800, "note": "the attic workstation", "machine": 3}
```

The answer shows the token once; only its hash is kept.

<!-- body: EnrolmentCreated -->
```json
{"token": "paapeos_enrol_...", "expires_at": "2026-01-01T12:30:00Z"}
```

### `POST /api/v1/tasks`

Submits a task under a profile of the server (`[pool.profiles.<name>]`).
The task never names a machine: it says what it needs.

<!-- body: TaskRequest -->
```json
{
  "name": "release-build",
  "kind": "build",
  "profile": "builds",
  "spec": {
    "type": "process",
    "command": "cargo",
    "args": ["build", "--release", "--locked"],
    "env": [
      {"name": "CARGO_TERM_COLOR", "value": "never"},
      {"name": "REGISTRY_TOKEN", "secret": "registry"}
    ],
    "workdir": "src"
  },
  "inputs": [
    {"type": "git", "url": "https://git.example.org/team/app.git", "commit": "0123456789abcdef0123456789abcdef01234567", "path": "src"}
  ],
  "requirements": {
    "cpu_millis": 4000,
    "memory_bytes": 8589934592,
    "disk_bytes": 21474836480,
    "timeout_seconds": 3600,
    "arch": "amd64",
    "os": "linux",
    "labels": {"trust": "builds"},
    "preferred_labels": {"self.zone": "attic"},
    "runners": ["process"],
    "isolation": "best_effort",
    "network": "allowed"
  },
  "retry": "idempotent",
  "max_attempts": 3,
  "priority": "normal",
  "idempotency_key": "release-2026-01-01"
}
```

| Field | Default | Rules |
|---|---|---|
| `name`, `kind`, `profile` | required | letters, digits, `-`, `_`, `.`; at most 63 |
| `spec` | required | `{"type": "process", "command", "args", "env", "workdir"}`, `{"type": "container", "image", "command", "args", "env"}` or `{"type": "vm", "image": "sha256:<64 hex>", "command", "args", "env"}`. A command runs as it is, with no shell; at most 256 arguments |
| `spec.env[]` | none | `{"name", "value"}`, `{"name", "value", "sensitive": true}` (kept out of every read, redacted from output on a best-effort basis) or `{"name", "secret"}` (the machine fills it from a secret of its own: the value never travels). At most 128 |
| `inputs[]` | none | `{"type": "bundle", "digest": "sha256:<64 hex>", "path"}` or `{"type": "git", "url", "commit": "<40 or 64 hex>", "path"}`; paths relative to the scratch directory. At most 32 |
| `requirements.cpu_millis` | `1000` | thousandths of a processor |
| `requirements.memory_bytes` | 512 MiB | at least 256 MiB for a `vm` |
| `requirements.disk_bytes` | `0` | scratch disk |
| `requirements.timeout_seconds` | `3600` | at most 7 days |
| `requirements.arch` | any | `amd64`, `arm64`, `arm`, `x86`, `riscv64`, `ppc64le`, `s390x`, `loongarch64` |
| `requirements.os` | any | `linux`, `macos`, `windows`, `freebsd`, `android` |
| `requirements.gpu` | none | `{"count", "vendor", "min_memory_bytes"}`; each device reserved by id |
| `requirements.labels` | none | the machine must have each, with this value; keys under `self.` match what machines say of themselves; keys under `self.cluster.` (a node's name) are refused, since they would name one machine |
| `requirements.preferred_labels` | none | only break a tie between machines that score the same |
| `requirements.runners` | any that fits | `process`, `container`, `cluster` |
| `requirements.isolation` | `best_effort` | `required`: only a runner that enforces every limit asked for (processor, memory, time; disk when `disk_bytes` > 0; network when `network` is `none`). With `network` `none`, only a runner that cuts the network, whatever the isolation |
| `requirements.network` | `allowed` | `none` forbids it |
| `retry` | `never` | `never`: an attempt whose outcome is not known leaves the task waiting for an operator; `idempotent`: it may run again, up to `max_attempts` |
| `max_attempts` | `3` | 1 to 10 attempts that start; one given up or refused before it started does not count (the task's `runs` counts those that started), but a task is out of attempts after 100 in all |
| `priority` | `normal` | `interactive`, `normal`, `batch` |
| `idempotency_key` | none | at most 128 characters; submitting again with the same key and the same request gives back the first task (`replayed: true`), with another request `conflict` |

The profile is checked first: its commands or images, its limits, runners,
secrets, the operator labels it puts on the task, and its isolation. A
refusal is `policy`, and audited. The answer is `{"task", "replayed"}`,
`task` being the task as stored, redacted.

### `POST /api/v1/tasks/{id}/cancel` and `POST /api/v1/tasks/{id}/retry`

No body. Cancel ends a task that waits at once; one whose attempt was handed
out becomes `cancelling` until its machine confirms (`cancelled`), or
`cancel_uncertain` if the machine is never heard from again. Retry applies
only to a task in `attempt_uncertain` (a `never` task whose last attempt's
outcome is not known) with attempts left, and queues it for another attempt, which may run its
work twice. Both answer `{"task"}`.

### Machines

- `POST /api/v1/pool/machines/{id}/drain` with `{"drain": true}` keeps the
  machine from taking new work (what it runs finishes); `{"drain": false}`
  lets it take work again. Draining survives the agent's restarts.
- `PUT /api/v1/pool/machines/{id}/labels` replaces its operator labels:

  <!-- body: LabelsRequest -->
  ```json
  {"labels": {"trust": "builds", "zone": "attic"}}
  ```

  Keys under `self.` are refused: only the machine says those.
- `DELETE /api/v1/pool/machines/{id}` drains the machine first, so nothing
  new is placed on it, then revokes its credential and removes it. Its
  reservations go back to the queue; its running attempts become
  uncertain and follow their lease. A removal that fails leaves the
  machine drained. The answer is
  `{"machine", "attempts"}`: the attempts left uncertain.

All three answer the machine's view (but `DELETE`), and are audited.

### `PUT /api/v1/pool/bundles/{digest}`

An input bundle is a tar archive named by the SHA-256 of its content. A task names it in its `inputs` (`{"type": "bundle", "digest": "sha256:...", "path": "src"}`), and an operator uploads it, before or after submitting. The digest is in the path, the piece is the body (`application/octet-stream`, at most 1 MiB), and the query says where it starts and whether it is the last:

`PUT /api/v1/pool/bundles/sha256:<64 hex digits>?offset=1048576&last=true`

- Pieces go in order; a piece sent again after a lost answer changes nothing, one that leaves a gap is refused.
- With `last=true` the whole is checked against the digest; what does not match is discarded (`invalid`).
- A bundle already kept is answered as complete to any piece: nothing needs to be sent twice.
- A bundle larger than `[pool] bundle_bytes`, or more than `[pool] bundles_total_bytes` in all, is refused (`invalid`).

It answers how much of the bundle the server has, and the bundle once complete:

<!-- body: BundleAnswer -->
```json
{
  "bytes": 2097152,
  "bundle": {
    "digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    "bytes": 2097152,
    "complete": true,
    "used_unix": 1790000000
  }
}
```

The server keeps bundles beside its state file, in `<path>.bundles/`. Without a state file it keeps them in memory, at most 64 MiB each and 256 MiB together. The start of an upload, its end and every refusal are audited.

### `GET /api/v1/pool/bundles` and `DELETE /api/v1/pool/bundles/{digest}`

The list holds every bundle, complete or half sent:

<!-- body: BundleList -->
```json
{"enabled": true, "bundles": []}
```

`DELETE` removes one and answers `{"digest"}`; it is refused (`state`) while a task that is not over names it. The server removes by itself, about once an hour, the bundles nobody sent, fetched or needed for `[pool] bundle_days`; it never removes one that an unfinished task names.

## Reading

- `GET /api/v1/pool/machines` answers `{"enabled", "machines"}`. Each
  machine's view is `{"machine", "connectivity", "available",
  "attempts"}`: the machine as it registered (with its operator labels,
  last sample, incarnation and whether it drains), `online`, `stale` or
  `offline`, what is free for tasks after every commitment, and how many
  attempts it holds.
- `GET /api/v1/pool/machines/{id}` answers one such view.
- `GET /api/v1/tasks?active=true&before=<id>&limit=50` answers
  `{"enabled", "tasks", "next"}`, newest first (at most 500 a page).
  `active=true` leaves out the tasks that ended; `next` is the `before` of
  the next page.
- `GET /api/v1/tasks/{id}` answers `{"task", "attempts", "why"}`: the
  task, every attempt (machine, incarnation, state, exit code, reason,
  times, GPU devices, score), and `why`, what the scheduler thought of
  every machine at its last placement: a score
  (`{"total", "slack", "spread", "gpu_penalty", "locality"}`) or the
  reasons it was left out.
- `GET /api/v1/tasks/{id}/logs?after_generation=1&after_seq=40&limit=200`
  answers `{"chunks", "next"}`, oldest first, at most 1000 a page. Each
  chunk is `{"attempt": {"task", "generation"}, "chunk": {"seq",
  "stream", "received_unix", "text"}}`; `stream` is `stdout`, `stderr` or
  `agent` (the agent's own lines). Give both cursor parameters, or
  neither. The server keeps `[pool] task_log_bytes` per task, dropping the
  oldest first.

Sensitive values and secrets never appear in a read; output is redacted of
the values the server knows of, on a best-effort basis.

### Why a machine was left out

| `reason` | Fields | Meaning |
|---|---|---|
| `offline` | | it stopped reporting |
| `stale` | | its newest sample is too old |
| `not_reconciled` | | it has not reported since the server started |
| `draining` | | an operator drains it |
| `on_battery` | `percent` | it is not plugged in, and `[pool.power]` refuses that |
| `low_battery` | `percent`, `min` | its charge is under `min_battery_percent`, or has not risen far enough above it again; `min` is the charge from which it takes work again |
| `hot` | `millicelsius` | it is at `max_temperature_celsius` or more, still cooling, or slowed down by heat |
| `power_unknown` | | a phone that does not say whether it is plugged in |
| `phone` | | a phone, and the task's profile leaves phones out |
| `not_phone` | | not a phone, and the task's profile runs on phones only |
| `arch`, `os` | `wanted`, `has` | not the architecture or system the task needs, compared with what the runner that would run it runs on (`has`): a runner's `platform` when it has one (a container engine that runs Linux in a virtual machine on macOS or Windows), else the machine's own |
| `runner` | | no runner of it carries out the spec (or fetches the task's inputs: the cluster runner fetches none), or none the task accepts |
| `isolation` | `missing` | the task requires limits no fitting runner enforces |
| `label` | `key`, `wanted`, `has` | a required label is missing or has another value |
| `too_small` | `resource`, `requested`, `allocatable` | it never fits there, even empty |
| `insufficient` | `resource`, `requested`, `available` | not enough is free now |
| `held` | `task` | it is held for a task that has waited too long |
| `refused` | `kind`, `message` | it refused an earlier attempt of the task for want of something, at its agent's current start, less than ten minutes ago |

`resource` is `cpu`, `memory`, `disk`, `tasks` (attempts at once) or `gpus`.

### States

| Task state | Means |
|---|---|
| `queued` | waits for a machine |
| `reserved` | capacity is committed on a machine; its agent has not fetched it |
| `dispatched` | the agent fetched it and has not started it |
| `running` | the agent started it; its lease is renewed |
| `uncertain` | its machine is not heard from; it may still run |
| `cancelling` | cancelled; its machine has not confirmed yet |
| `attempt_uncertain` | a `never` task whose last attempt's outcome is not known: an operator retries or cancels it |
| `succeeded`, `failed` | it ended |
| `attempts_exhausted` | no attempt left |
| `cancelled` | cancelled, confirmed |
| `cancel_uncertain` | cancelled, and its machine was never heard from again |

An attempt is `reserved`, `dispatched`, `running`, `uncertain`, then one of
`succeeded`, `failed`, `refused` (nothing ran), `fenced` (its agent killed
it when its lease ran out), `expired` (the lease and its margin ran out
without a word), `cancelled` or `abandoned` (never started).

## Machines: the agent's protocol

An agent ([reference](agent.md)) always calls the server; the server
never opens a connection to a machine. The decisions behind the protocol
are in [ADR 10](../adr/0010-agent-protocol.md).

```mermaid
sequenceDiagram
    participant A as agent
    participant S as server
    A->>S: POST /api/v1/pool/join (enrolment token, registration)
    S-->>A: machine id, credential (shown once), timing
    A->>S: POST /api/v1/pool/session (registration)
    S-->>A: incarnation, timing
    loop every heartbeat_seconds
        A->>S: POST /api/v1/pool/heartbeat (incarnation, sample, held attempts)
        S-->>A: renewed, fence, cancel
    end
    A->>S: POST /api/v1/pool/work (incarnation, wait_seconds)
    S-->>A: an attempt (or none after the wait)
    Note over A: checks its inputs, its runner, its limits
    A->>S: POST /api/v1/pool/attempts/start (attempt)
    S-->>A: run: true, lease_seconds
    A->>S: POST /api/v1/pool/attempts/logs (numbered pieces)
    A->>S: POST /api/v1/pool/attempts/report (attempt, outcome)
    S-->>A: the task's state
```

Every call about an attempt carries its **fencing token**, which names the
task, the attempt's generation, the machine and the incarnation it was
given to. A call whose token is not the task's current attempt is refused
(`not_current`) and audited; one from an older incarnation is refused
(`old_incarnation`).

<!-- body: AttemptRef -->
```json
{"task": 7, "generation": 1, "machine": 3, "incarnation": 12}
```

### `POST /api/v1/pool/join`

No sign-in: the body carries the enrolment token and what the machine is.
Joining again with the same `identity` (a stable id of the hardware or the
system, at least 16 characters) replaces the machine: same id, a new
credential, its drain kept, its operator labels dropped. It needs proof:
`credential`, the machine's current credential (the agent sends it when it
joins again from its directory), or a token made for that machine;
otherwise the join is refused (`enrolment`) and the machine is untouched.
The machine views show a fingerprint of the identity (`sha256:` and 12 hex
digits), not the identity.

<!-- body: JoinRequest -->
```json
{
  "token": "paapeos_enrol_...",
  "registration": {
    "name": "attic-workstation",
    "identity": "3f1e0c5a9b7d2e4f6a8c0b1d3e5f7a9c",
    "arch": "amd64",
    "os": "linux",
    "os_version": "Linux 6.12",
    "cpu_cores": 16,
    "memory_bytes": 68719476736,
    "disk_bytes": 1000204886016,
    "gpus": [{"id": "GPU-00000000-0000-0000-0000-000000000000", "name": "a GPU model", "vendor": "NVIDIA", "memory_bytes": 25769803776}],
    "labels": {"self.zone": "attic", "self.tool.cargo": "1.100"},
    "runners": [
      {"kind": "process", "enforces": {"time": true}},
      {"kind": "container", "enforces": {"cpu": true, "memory": true, "time": true, "network": true}, "platform": {"os": "linux", "arch": "amd64"}}
    ],
    "allocatable": {"cpu_millis": 14000, "memory_bytes": 60129542144, "disk_bytes": 500000000000, "max_tasks": 8},
    "storage_group": null,
    "agent_version": "0.10.0"
  }
}
```

The answer carries the credential once; the agent keeps it in a file only
its user can read.

Anyone can call this route, so nothing the caller says is written in the
audit log before its token is proven: joins refused before that (a
registration that breaks a rule, a token unknown, used or expired) are
counted and written at most once a minute, as actor `anonymous`, with how
many and the last reason. A join that succeeds is written as the machine.

<!-- body: JoinResponse -->
```json
{"machine": 3, "name": "attic-workstation", "credential": "paapeos_machine_...", "timing": {"heartbeat_seconds": 10, "lease_seconds": 45, "poll_seconds": 25}}
```

A machine may not announce the `cluster` runner, and every label it gives
must be under `self.` (but not `self.cluster.`).

### `POST /api/v1/pool/session`

`{"registration"}`, sent every time the agent starts. It answers
`{"machine", "incarnation", "timing"}`. What the previous start held is
settled: a reservation follows the new incarnation, an attempt fetched and
never started is abandoned, a running one becomes uncertain.

### `POST /api/v1/pool/heartbeat`

<!-- body: HeartbeatRequest -->
```json
{
  "incarnation": 12,
  "sample": {
    "seq": 1042,
    "received_unix": 0,
    "cpu_free_millis": 9500,
    "memory_free_bytes": 40000000000,
    "disk_free_bytes": 400000000000,
    "usage": [{"attempt": {"task": 7, "generation": 1}, "cpu_millis": 3900, "memory_bytes": 6000000000, "disk_bytes": 2000000000}]
  },
  "held": [{"task": 7, "generation": 1, "machine": 3, "incarnation": 12}],
  "packages": {
    "os": {"id": "debian", "version_id": "12", "pretty": "Debian GNU/Linux 12 (bookworm)"},
    "format": "dpkg",
    "packages": [{"name": "libssl3", "version": "3.0.11-1~deb12u2", "source": "openssl"}],
    "pending": [{"name": "libssl3", "installed": "3.0.11-1~deb12u2", "candidate": "3.0.15-1~deb12u1", "security": true}],
    "reboot_required": false,
    "at": 1767225600,
    "lists_refreshed_at": 1767200000,
    "can_apply": true
  },
  "maintenance": {"run": "1767225600-41", "state": "waiting"},
  "network": {
    "look": {
      "seat": {
        "address": "192.0.2.11", "prefix": 24, "hardware": "00:00:5e:00:53:0b",
        "gateway": "192.0.2.1", "gateway_hardware": "00:00:5e:00:53:01",
        "medium": "cable", "speed": 1000, "beside_server": true
      },
      "neighbours": [{"address": "192.0.2.1", "hardware": "00:00:5e:00:53:01"}]
    },
    "result": {
      "id": 1767225600001,
      "bursts": [
        {"address": "192.0.2.1", "answer": "timed", "sizes": [56, 1456], "times": [[1712, 1698], [2105, 2098]]},
        {"address": "192.0.2.60", "answer": "silent"}
      ],
      "announced": [["192.0.2.60", {"name": "Upstairs", "kinds": ["printer"]}]]
    }
  }
}
```

`packages` is in a heartbeat only when the server's last answer said
`wants_packages` (an older server refuses the field): the first time, when
the package database changed, and once a day. It is bounded as the one of a
registration (20 000 packages, 200 characters a text); a larger one refuses
the heartbeat (`invalid`), and so does a body over 2 MiB (HTTP 413).
`"pending_unknown": true` says that the package manager could not tell what
waits, so an empty `pending` does not mean that nothing does.
`can_apply` says that the machine's administrator lets the server ask for its
security updates ([ADR 56](../adr/0056-machine-packages.md)); a registration's
report has it too.

`maintenance` is in a heartbeat only while the server's last answer names a
run (`maintenance`, below). `state` is `waiting`, `done` or `failed`, with why
in `detail` (at most 300 bytes). An end is first said in a heartbeat that
carries `packages` as they are after it, or after that one.

`network` is in a heartbeat only when the server's last answer said
`wants_network` (an older server refuses the field): `look` when what the
machine sees changed and every ten minutes, `result` once for the turn the last
answer gave (`measure`, below). See [ADR 94](../adr/0094-the-network-measures-itself.md).

- `look.seat` is its place on the network of its default route; absent when it is
  on none. `medium` is `cable`, `air` or `unknown`. `inside` says that it is a
  virtual machine, or a container with a network of its own, and
  `beside_server` that it reaches the server at an address of that network.
- `look.neighbours` are the devices in the system's table of neighbours, at most
  512.
- `result.bursts` has the devices of the turn, at most 32. `answer` is `timed`,
  `slow` (as a device without a cable; its place is not measured), `heard`,
  `present` (it answered no echo, but its hardware address did), `silent` or
  `lossy`. `times` has, for each of up to eight `sizes` in bytes, up to 64
  round-trip times in tenths of a microsecond.
- `result.announced` is what the devices announce of themselves on the network: a
  name, and `kinds` among `router`, `printer`, `media`, `phone`, `console`,
  `storage`, `computer` and `portable`.
- `result.failed` says why nothing could be measured from there.

An updated agent can include `sample.interfaces`, an array of up to 64
entries such as `{"name":"eth0","address":"192.0.2.10","prefix":24}`.
The agent omits loopback, link-local, unspecified, multicast and broadcast
addresses. Each entry carries an IPv4 or IPv6 prefix length. Older samples
without this field yield an empty list. The lab map uses the last sample
to connect the machine to its interfaces, addresses and subnets.

A machine with a battery can include `sample.power`, as
`{"battery_percent": 58, "charging": false, "temperature_millicelsius": 31000,
"throttled": false}`, every field optional: the charge from 0 to 100,
whether it is on external power (charging, or full and plugged in), the
battery's temperature and whether the system slowed its processors down for
heat. The server refuses a charge over 100 or a temperature outside -50 °C
to 200 °C (`invalid`). What `[pool.power]` makes of it keeps new tasks from
the machine; the limits it went past are in the machine's view as
`resting` (`hot`, `low`).

A registration of a phone says `"phone": true` (`paapeos-agent join
--phone`); one whose `os` is `android` is a phone without saying so. A
task's `requirements.phones` is written by its profile,
whatever a request says.

`seq` goes up by one each time; a sample that is not newer than the one
the server has is ignored (`sample_ignored`). Freshness is judged by when
the server received it, never by the machine's clock: the server sets
`received_unix` itself (an agent sends `0`). `held` is every
attempt the agent holds.

<!-- body: HeartbeatResponse -->
```json
{
  "renewed": [{"task": 7, "generation": 1, "machine": 3, "incarnation": 12}],
  "fence": [],
  "cancel": [],
  "sample_ignored": false,
  "timing": {"heartbeat_seconds": 10, "lease_seconds": 45, "poll_seconds": 25},
  "upgrade": "1.2.4",
  "wants_packages": true,
  "maintenance": "1767225600-41",
  "wants_network": true,
  "measure": {"id": 1767225600001, "targets": ["192.0.2.1", "192.0.2.60"], "decks": 50, "names": true}
}
```

- `wants_packages`: absent unless the server keeps package reports; the agent
  may then send `packages`.
- `maintenance`: absent unless an update run asks this machine for its
  security updates. It names the run until the machine said how it ended and
  reported its packages after that; the agent asks its helper once per run. It
  says nothing of what to install: the machine decides that.
- `wants_network`: absent unless the server measures its network (`[network]
  measure`); the agent may then send `network`.
- `measure`: absent unless it is this machine's turn to time the devices of its
  network. It is named until its result came; one machine of a network has a
  turn at a time. `decks` is how many echoes of each size each device gets, and
  `0` asks only who answers. With `names` the machine asks the devices to
  announce themselves too.
- `upgrade`: absent unless `[pool.upgrade]` asks this machine to run that
  newer agent version now; its release passed the signature check. An agent
  that does not upgrade itself ignores it. A machine of the pool's lists has
  the same version in `wanted_agent_version` while it runs an older one the
  policy would take there, whether or not it is its turn.
- `renewed`: their leases now last `lease_seconds` more. The agent counts
  that from when it **sent** the heartbeat, so its deadline comes first.
  A dispatched attempt the agent still prepares (fetching its inputs) is
  renewed too: the server keeps it for `dispatch_timeout_seconds` more, and
  the agent gives up preparing it when its own lease runs out.
- `fence`: kill them now and report nothing; they are not current.
- `cancel`: ask them to stop, kill them after the grace period, report
  `cancelled`.

An attempt the agent holds whose lease it could not renew in time is
killed, with its whole process tree, and reported `fenced`.

### `POST /api/v1/pool/work`

<!-- body: WorkRequest -->
```json
{"incarnation": 12, "wait_seconds": 25}
```

Held open up to `wait_seconds` (at most `poll_seconds`) until an attempt is
reserved for this machine. The answer is `{"work": null}`, or:

<!-- body: WorkResponse -->
```json
{
  "work": {
    "attempt": {"task": 7, "generation": 1, "machine": 3, "incarnation": 12},
    "name": "release-build",
    "spec": {"type": "process", "command": "cargo", "args": ["build", "--release"], "env": []},
    "inputs": [{"type": "bundle", "digest": "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"}],
    "requirements": {"cpu_millis": 4000, "memory_bytes": 8589934592, "timeout_seconds": 3600},
    "runner": "process",
    "gpus": []
  }
}
```

The attempt is now `dispatched`. `gpus` are the device ids it holds.
Sensitive values reach only the machine the attempt was given to.

### `POST /api/v1/pool/attempts/start`

<!-- body: StartRequest -->
```json
{"attempt": {"task": 7, "generation": 1, "machine": 3, "incarnation": 12}}
```

Sent after the agent checked the inputs, the runner and the limits, and
before anything runs. It answers `{"run": true, "lease_seconds": 45}` (the
attempt runs and its lease starts), or `{"run": false, ...}` when the task
was cancelled meanwhile: nothing may run.

<!-- body: StartResponse -->
```json
{"run": true, "lease_seconds": 45}
```

### `POST /api/v1/pool/attempts/logs`

<!-- body: LogsRequest -->
```json
{
  "attempt": {"task": 7, "generation": 1, "machine": 3, "incarnation": 12},
  "pieces": [
    {"seq": 1, "stream": "stdout", "text": "Compiling app v1.0.0\n"},
    {"seq": 2, "stream": "agent", "text": "input bundle checked\n"}
  ]
}
```

Pieces are numbered per attempt from 1; a piece already stored is not
stored twice, so sending again after a lost answer is safe. At most 64 KiB
of text a piece. It answers `{"accepted"}`, the number of new pieces. The
agent redacts the values it knows to be secret before sending, and the
server redacts the sensitive values it knows of again.

### `PUT /api/v1/pool/attempts/artifacts`

A piece of a file the current attempt left ([ADR 29](../adr/0029-studio.md)), sent by the agent after a successful run of a task that names an artifact directory (`"artifacts": "out"` in its request), before its report. The attempt is named in the query, the piece is the body (`application/octet-stream`, at most 1 MiB):

`PUT /api/v1/pool/attempts/artifacts?task=7&generation=1&machine=3&incarnation=12&name=web/index.html&offset=0&sha256=<64 hex digits>`

- `name` is the file's path inside the artifact directory: at most four parts of letters, digits, `.`, `_` and `-`, none starting with `.`. The agent never follows a symbolic link.
- Pieces go in order (`offset` is where the piece starts); a piece sent again after a lost answer changes nothing, one that leaves a gap is refused.
- The last piece carries the whole file's `sha256`; a file that does not match it is discarded (`invalid`).
- Only the current attempt, from the machine and start it was given to, is heard (`not_current`, `old_incarnation`, recorded like every such refusal); a task that names no artifact directory, more than 64 files an attempt and more than `[pool] artifact_bytes` a task (4 GiB by default) are refused (`invalid`).

It answers `{"bytes", "artifact"}`: how much of the file the server has, and the file (`generation`, `name`, `bytes`, `sha256`) once complete. The server keeps artifacts beside its state file, in `<path>.artifacts/` (in memory without one). The cluster runner collects no artifacts, so such a task never goes to it. Viewers list them with `GET /api/v1/tasks/{id}/artifacts` and download one with `GET /api/v1/tasks/{id}/artifacts/{generation}/{name}`.

### `GET /api/v1/pool/attempts/bundles/{digest}`

The bundle `digest` as a download, for a machine whose current attempt names it in its inputs, from the agent's current start: before the attempt starts, and while it runs. Any other machine, bundle or moment is refused (`policy`) and recorded; a bundle the server does not have whole answers `not_found`. The agent checks what it received against the digest before it unpacks anything.

### `POST /api/v1/pool/attempts/report`

<!-- body: ReportRequest -->
```json
{"attempt": {"task": 7, "generation": 1, "machine": 3, "incarnation": 12}, "outcome": {"outcome": "succeeded", "exit_code": 0}}
```

| `outcome` | Fields | When |
|---|---|---|
| `succeeded` | `exit_code` | it exited with success |
| `failed` | `exit_code`, `reason` | it exited with an error, was killed, or ran out of time |
| `refused` | `kind`, `reason` | nothing ran: `input_mismatch`, `input_unavailable`, `runner_unavailable`, `limit_unavailable` or `unsupported` |
| `fenced` | `reason` | the agent killed it when its lease ran out |
| `cancelled` | | it stopped because it was cancelled |

The server takes a report only from the task's current attempt, while it
runs or is uncertain (before the margin after its lease runs out); a
refusal may also come before it started. A late result is refused
(`not_current`) and audited, and changes nothing. It answers
`{"task": "<state>"}`, the task's state afterwards.

<!-- body: ReportResponse -->
```json
{"task": "succeeded"}
```

What becomes of the task:

- `succeeded`: it succeeded.
- `failed`: an `idempotent` task with attempts left goes back to the queue;
  otherwise it failed (or ran out of attempts).
- `refused`: it never ran, so it goes back to the queue while attempts are
  left, keeping its place; but `input_mismatch` fails it, since the same
  content would be fetched anywhere.
- `fenced`: its outcome is not known: an `idempotent` task goes back to the
  queue, a `never` task waits for an operator (`attempt_uncertain`).
- `cancelled`: it is cancelled.

## Limits

| What | Most |
|---|---|
| A name (machine, task, kind, profile) | 63 characters |
| Labels on a machine or a task | 32, keys and values of 63 characters |
| Arguments, environment variables, inputs | 256, 128, 32 |
| One argument; one variable's value; the command | 8 KiB; 32 KiB; 4 KiB |
| Attempts of a task | 10 (3 by default) |
| A task's time limit | 7 days (1 hour by default) |
| An enrolment token's life | 7 days, at least one minute (15 minutes by default) |
| Output kept per task | `[pool] task_log_bytes` (1 MiB by default) |
| One input bundle; all of them | `[pool] bundle_bytes` (1 GiB by default); `bundles_total_bytes` (8 GiB) |
| Attempts a machine runs at once | 1024 |
