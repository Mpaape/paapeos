# 10. The agent protocol: pull only, single-use enrolment, fenced attempts

Date: 2026-12-15. Status: proposed.

## Context

The pool (ADR 9) needs an executor that runs on any machine: Linux, macOS
or Windows, any architecture, often behind NAT or a firewall, sometimes on
a laptop that sleeps. Joining must be one command. And the executor runs
whatever the server tells it to: submitting a task is remote execution of a
command, the most dangerous thing paapeOS can do. Who may ask for it, what a
machine may do with its credential and what happens when the network fails
have to be decided before the first line of the agent runs a process.

## Decision

### The agent always calls; the server never does

`paapeos-agent`, one Rust binary, opens every connection, over the same JSON
API as every other client, through `paapeos-client`. The server needs no
route to a machine. Work arrives as the answer to a long poll the agent
holds open (at most the server's `poll_seconds`, always shorter than a
lease). The routes are declared in the route catalog like every other route,
and their bodies are `paapeos_core::api::pool`:

| Route | Caller | What |
|---|---|---|
| `POST /api/v1/pool/join` | a token holder | join with an enrolment token |
| `POST /api/v1/pool/session` | machine | the agent started: new incarnation |
| `POST /api/v1/pool/heartbeat` | machine | sample, held attempts; leases |
| `POST /api/v1/pool/work` | machine | long poll for an attempt |
| `POST /api/v1/pool/attempts/start` | machine | may it run now? |
| `POST /api/v1/pool/attempts/logs` | machine | output, in numbered chunks |
| `POST /api/v1/pool/attempts/report` | machine | how it ended |
| `GET /api/v1/pool/attempts/bundles/{digest}` | machine | an input bundle its current attempt names |
| `POST /api/v1/pool/enrolments` | operator | a new enrolment token |
| `GET /api/v1/pool/machines` | viewer | machines, connectivity, free capacity |
| `POST .../machines/{id}/drain`, `PUT .../labels`, `DELETE .../{id}` | operator | drain, label, remove |
| `POST /api/v1/tasks`, `.../{id}/cancel`, `.../{id}/retry` | operator | submit, cancel, retry |
| `GET /api/v1/tasks`, `.../{id}`, `.../{id}/logs` | viewer | tasks, attempts, why, output |

Every operator call is audited, accepted or refused (ADR 4). So is every
refused call from a machine about an attempt that is not current.

### Enrolment: one token, used once, for a short time

- An operator creates an enrolment token. It carries 256 random bits, is
  shown once, and only its SHA-256 is stored, with who created it, a note
  and an expiry (15 minutes by default, from one minute to seven days).
- The agent joins with the token and what the machine is. In one
  transaction the server spends the token, creates the machine (or, for a
  physical identity already in the pool, re-enrols it: same id, new
  incarnation, never a twin) and stores the hash of a new **machine
  credential**, which it returns once. If any step fails, nothing is written
  and the token stays usable.
- A refused join does not say whether the token was unknown, used or
  expired; the audit log does. Since the route is public, those refusals
  are counted and written at most once a minute as `anonymous`, never in
  the name the caller gave, so a flood of joins cannot fill the log or push
  the operators' events out of view.

### The machine credential and its role

- The credential carries 256 random bits; the server keeps its SHA-256,
  bound to one machine. The agent keeps it, with the server's address, in a
  file only its own user can read (mode `0600` on Unix; on Windows, the
  user's own data directory, which only the user, the administrators and
  the system can read, since the agent sets no access list itself), and
  never writes it to a log. Every type that holds a token or
  a credential prints `[hidden]` in its debug output.
- It has the role `machine`, ranked below `viewer`. A machine reaches only
  the machine routes, and only about itself: its own heartbeat, its own
  attempts. It reads no module and acts on nothing. A machine credential is
  a bearer token only, never a browser session, and the role cannot be given
  to a token in `[[auth.tokens]]`: machine credentials come from joining
  only.
- Removing the machine revokes the credential. Re-enrolling the identity
  replaces it, but only with proof: the machine's current credential (the
  agent sends it when it joins again from its directory, and only to its
  server), or a token the operator made for that machine. A token made for
  no machine only adds new ones, so one token cannot evict and take over
  every machine whose identity it learns. The read API shows a fingerprint
  of the identity, not the identity.

### The agent only works for its server

The agent talks to the address it joined and nowhere else. It does not
follow a redirect to another origin, and it runs only what comes back from
its own requests to that address. HTTPS is verified against the system's
roots or a CA given at join. Plain HTTP is accepted only for an `http://`
address the operator gave on purpose, with a warning, and the threat model
below treats that network as trusted.

### Incarnations, leases and fencing

- Every start of the agent opens a **session** and gets a new incarnation.
  Every later call names it; a call from an older incarnation is refused,
  and that agent must open a new session. Once told so, it kills what that
  session held and sends nothing more for it, not even the report of an
  attempt that had just ended. What the previous start held is
  settled then: a reservation follows the new incarnation, a dispatch that
  was never started is abandoned, a running attempt becomes uncertain.
- A heartbeat carries a load sample with an increasing number (older ones
  are ignored) and the attempts the agent holds. The answer lists the leases
  renewed, the attempts to **fence** (kill and forget: the server does not
  know them or they are no longer current) and those to stop because they
  were cancelled.
- The agent counts a lease from the moment it **sent** the heartbeat that
  renewed it, so its own deadline always comes before the server's. It
  holds that deadline on two clocks, the monotonic one and the wall clock,
  and takes the first to say so: the monotonic clock stops while the
  machine sleeps, so a woken laptop would otherwise run on past a lease the
  server already expired. When a lease runs out without renewal, the agent
  kills the attempt's whole process group (on Windows the job object that
  holds everything the task started) and reports `fenced`, never success.
  The server waits for the lease and a margin before anything runs again
  (ADR 9).
- Before running an attempt, the agent checks every input against its
  digest (and refuses on a mismatch), then asks to **start** it. It runs it
  only if the server accepts; a cancelled attempt is never started.
- The command and its arguments are executed directly, never through a
  shell; a container goes through a container engine's command line when
  one is installed. Each attempt has its own scratch directory, removed
  afterwards.
- Output goes in chunks of at most 64 KiB, numbered; a resent chunk is
  ignored, and a task keeps a bounded amount (`[pool] task_log_bytes`), its
  oldest output dropped first. The agent sends a report until it is
  answered; the server accepts it only from the current attempt, so a late
  report from an old attempt changes nothing.

### Threat model

| Threat | What limits it |
|---|---|
| Someone submits a command to run everywhere | Only an operator submits. A task names a profile of `[pool.profiles]`, which lists the commands or images, resources and secrets allowed; free-form commands need a profile that allows them. Every submit is audited. The pool is off until enabled. |
| An enrolment token leaks | Used once, expires soon, stored as a hash. The machine that joined with it is listed, and an operator removes it. |
| A machine credential leaks, or a machine is taken over | It sees only the attempts given to that machine, with their sensitive values, and can lie only about its own attempts and load. It cannot read the lab, act, or reach another machine's work. Labels under `self.` are never trusted for policy; a profile places sensitive work through labels only an operator gives. |
| A late or replayed result | Refused unless it names the current attempt: task, generation, machine and incarnation. |
| A partition runs a task twice | Leases, fencing by the agent, `uncertain` instead of a requeue, and the `never` retry policy by default (ADR 9). |
| A secret leaks through the API or a log | Secrets travel by reference and are resolved on the machine. Sensitive values are replaced in every read answer. Logs are redacted on a best-effort basis: a secret split across chunks, encoded, or shorter than four bytes is not caught, and the documentation says so. |
| Someone impersonates the server | The agent talks only to the address it joined, with TLS verified. On plain HTTP, whoever controls the network can read the credential and send work: accepted only for a network the operator trusts. |
| The server itself is compromised | Then it can run anything every agent allows. The agent is meant to run as an ordinary user, not an administrator, and the operator chooses where agents run. This is the cost of the feature. |
| A flood of calls or output | Body sizes, chunk sizes, output per task and long-poll times are bounded. |

## Consequences

- A machine joins with one token and one command, wherever it is, with no
  open port; a server behind a proxy needs nothing new.
- The server's view of a machine is always a little old, and work starts
  within a long poll, not instantly. Leases and fencing cost a heartbeat
  every ten seconds per machine.
- A lost credential file means joining again with a token made for the
  machine, or removing it first.
- The web layer must refuse the `machine` role in `[[auth.tokens]]` and
  keep machine credentials out of browser sessions; this record makes that
  a rule.

## Amendment: the answer to a heartbeat may ask for an upgrade

The answer may name an agent version. An agent whose machine opted in
finishes what it holds, takes no new work meanwhile, and asks a root helper
of that machine for it ([ADR 53](0053-agent-upgrades.md)). Any other agent
ignores it.

## Amendment: the answer to a heartbeat may ask for security updates

The answer may name a run of security updates (`maintenance`) for a machine
whose report says its administrator allows it. The agent makes an empty
request, which a root helper of that machine takes, and its next heartbeats
say how the run stands ([ADR 56](0056-machine-packages.md)). The privileged
part is not a task: it takes no input, and no task kind runs as root.

## Alternatives

- **Push: the server connects to agents (or over SSH).** Every machine
  would need a reachable port, NAT would have to be opened, and the server
  would hold a key to every machine.
- **A stream (WebSocket, gRPC) instead of long polls.** More moving parts
  and a second protocol beside the JSON API, its sign-in and its route
  catalog, for latency the pool does not need.
- **Mutual TLS with a certificate per machine.** Stronger proof of identity,
  but enrolment would need a certificate authority. It can come later in
  front of the same credentials.
- **A slow password hash (Argon2) for tokens.** Needless for 256-bit random
  secrets, which no dictionary guesses (as in ADR 4).
- **A long-lived shared enrolment secret.** One leak would let anyone join,
  forever.
