# The machine pool and its scheduler

paapeOS can run work (a build, a conversion, a backup, a model run) on the
machines of a homelab. This page explains how: what a machine, a task and
an attempt are, how the scheduler decides where a task goes, and what
happens when the network, a machine or the server fails. The decisions and
their alternatives are in [ADR 9](../adr/0009-machine-pool-and-scheduler.md)
and [ADR 10](../adr/0010-agent-protocol.md); the routes are in
[the pool's API reference](../reference/pool-api.md).

## The idea in one paragraph

A task never names a machine. It says what it needs (processors, memory,
scratch disk, time, an architecture or a system, GPUs, labels, a runner,
whether its limits must be enforced), machines say what they are and how
busy they are, and the scheduler, a pure function of the core, picks the
machine. An agent on the machine runs it, renewing a lease while it runs.
Every rule that keeps this safe lives in `paapeos_core::pool`, without I/O
and without a clock, so it is tested without a network or a cluster.

```mermaid
flowchart LR
    operator(["operator<br/>(CLI, web, API)"]) -- "submit, cancel, retry,<br/>enrol, drain, label" --> api
    subgraph server["paaped"]
        api["paapeos-web<br/>/api/v1/pool · /api/v1/tasks"]
        app["paapeos-app<br/>use cases · scheduler loop · recovery"]
        core["paapeos-core::pool<br/>schedule · plan · lifecycle · capacity"]
        store[("paapeos-store<br/>machines · tasks · attempts · output")]
        api --> app --> core
        app --> store
        app -. "TaskRunner port" .-> jobs["paapeos-providers<br/>Kubernetes Jobs"]
    end
    agent1["paapeos-agent<br/>Linux amd64"] -- "join · session · heartbeat ·<br/>work (long poll) · start · logs · report" --> api
    agent2["paapeos-agent<br/>macOS arm64"] --> api
    agent3["paapeos-agent<br/>Windows + GPU"] --> api
    jobs --> cluster[("a cluster's nodes")]
```

Arrows point the way connections go: **agents always call the server**,
never the other way round, so a machine behind NAT or a firewall joins
with no open port.

## Machines

A machine joins with a **single-use enrolment token** an operator creates
(valid for 15 minutes by default; only its hash is kept), and
trades it for a **credential** of its own, with the role `machine`. That
credential reaches only the machine routes, and only about that machine.

What a machine announces when its agent starts:

- what it is: architecture, system, processors, memory, scratch disk, its
  GPUs each **by device id**, the runners it offers (`process`,
  `container`, `vm`) and, for each, which limits it can enforce;
- what it lends to the pool (`allocatable`), at most the whole machine;
- labels about itself, all under `self.` (`self.zone = "attic"`,
  `self.tool.cargo = "1.100"`), which a policy never trusts;
- an optional **storage group**: machines whose scratch space is the same
  storage, so its free space is counted once.

Every start of the agent opens a **session** and gets a new
**incarnation**; calls from an older one are refused. Every heartbeat
(10 s by default) carries a numbered **sample** of its load; a sample that
is not newer than the one kept is ignored. A machine without a fresh sample
is `stale`, and one not heard for longer is `offline`; neither gets new
work. **Drain** is an operator's decision, separate from connectivity: a
draining machine finishes what it runs, takes nothing new, and stays
draining through a restart of its agent.

A sample also says what the **battery** does, on a machine that has one, and
a machine says at registration whether it is a **phone**. A phone that is
not plugged in, hot, low on charge or silent about its power gets no new
work until a later sample says otherwise; a limit it went past must be left
behind by a margin, so it does not flap. An operator can give laptops the
same rules (`[pool.power] apply_to = "battery"`). Phones take only the tasks
of profiles that allow them, so a profile of small tasks is how phones get
small work and nothing else. What a machine already runs goes on.

One machine per **physical identity**: enrolling the same identity again
keeps the machine's id and drain, gives it a new credential and a new
incarnation, and drops the labels an operator gave it. It never makes a
twin. The identity is no password: a join enrols a machine already in the
pool again only with the credential it holds, or with a token an operator
made for that machine, and readers see only a fingerprint of it. A node of a cluster that also runs the agent is one machine with both
runners.

## Tasks and attempts

A **task** is what an operator asked for; an **attempt** is one try at it
on one machine. An attempt has a **generation** (1, 2, ...) and a **lease**
that each heartbeat renews. Only the task's current attempt is heard: every
call about an attempt names the task, the generation, the machine and its
incarnation, and anything else is refused and audited.

```mermaid
stateDiagram-v2
    [*] --> queued: submit
    queued --> reserved: the scheduler commits capacity
    reserved --> dispatched: the agent fetches it
    dispatched --> running: the server accepts its start
    reserved --> queued: not fetched in time, attempts left
    dispatched --> queued: not started, or refused, attempts left
    dispatched --> failed: an input does not match
    running --> succeeded
    running --> failed: failed, policy never
    running --> queued: failed, idempotent, attempts left
    running --> uncertain: heartbeats stop
    uncertain --> succeeded: its result arrives before the margin runs out
    uncertain --> queued: lease and margin passed, idempotent
    uncertain --> attempt_uncertain: lease and margin passed, never
    attempt_uncertain --> queued: an operator retries
    attempt_uncertain --> cancel_uncertain: an operator cancels
    running --> attempts_exhausted: idempotent, no attempt left
    dispatched --> attempts_exhausted: never ran, 100 attempts in all
    running --> cancelling: an operator cancels
    cancelling --> cancelled: the agent confirms
    cancelling --> cancel_uncertain: never heard again
    queued --> cancelled: an operator cancels
    succeeded --> [*]
    failed --> [*]
    cancelled --> [*]
    cancel_uncertain --> [*]
    attempts_exhausted --> [*]
```

The rules that matter most:

- **A lost machine makes an attempt uncertain, never failed.** When the
  server stops hearing from a machine, its running attempt becomes
  `uncertain`: it may still be running. A result that arrives before the
  margin after its lease runs out is still taken; after that the attempt
  is `expired`, and its outcome is not known.
- **The agent fences itself.** It counts its lease from when it *sent* the
  heartbeat that renewed it, so its deadline always comes before the
  server's. When it cannot renew in time, it kills the attempt's whole
  process tree and reports `fenced`, never success. So by the time the
  server lets another attempt start, the old one is dead.
- **The retry policy decides, not the scheduler.** `never` (the default)
  means a task whose attempt became uncertain stops at
  `attempt_uncertain` and waits for an operator, who retries or cancels it;
  it never runs again by itself. `idempotent` means running it twice does
  no harm: it is queued again, up to `max_attempts` attempts that started.
  An attempt that never started (given up, refused) does not count.
- **A late result changes nothing.** A report from an attempt that is no
  longer current (an older generation, an older incarnation) is refused
  and audited.
- **Cancelling** a task that waits ends it at once. One whose attempt was
  handed out waits for the machine to confirm (`cancelling`), and ends
  `cancel_uncertain` if the machine is never heard from again.
- **Inputs are immutable.** A task's inputs are a bundle named by its
  SHA-256 or a git commit by its full id. A bundle is read from the
  machine's bundle directory or downloaded from the server, which serves it
  only to a machine whose current attempt names it. The agent checks every
  input before it asks to start, and refuses on a mismatch, which fails the
  task: the same content would be fetched anywhere.
- **Outputs belong to attempts.** Output is kept per attempt, bounded per
  task, and redacted of sensitive values on a best-effort basis.
- **So do artifacts.** A task may name a directory of its scratch space
  (`artifacts`); after a successful run the agent sends every regular file
  in it, checked against its SHA-256, while the attempt is still current
  ([ADR 29](../adr/0029-studio.md)). The server keeps them beside its state
  file; viewers list and download them. The cluster runner keeps none, so
  such a task never goes to it.

## How the scheduler decides

The scheduler is `schedule(task, view)`: a function of a task and a view of
the pool (machines, what holds capacity, the time, the timing). It does no
I/O, reads no clock and returns either a placement or, for every machine,
why not.

```mermaid
flowchart TD
    task(["a queued task"]) --> filter
    subgraph filter["1. Filter: every reason is kept"]
        f1["online, reconciled, not draining,<br/>within [pool.power] where it rules the machine"]
        f2["a runner for the spec the task accepts,<br/>on the architecture and system it asks for<br/>(a runner's platform: Linux containers on a Mac)"]
        f3["with isolation required, one that enforces every limit asked for"]
        f4["required labels (an operator's, or self.* where the task asks for them);<br/>a phone only if the profile's phones allows it"]
        f5["fits at all: allocatable ≥ request, enough matching GPUs"]
        f6["fits now: processor, memory, scratch disk, a slot,<br/>free GPU devices, after every commitment"]
        f1 --> f2 --> f3 --> f4 --> f5 --> f6
    end
    filter -- "no machine left" --> wait(["waits: the reasons per machine are in the API"])
    filter -- "candidates" --> score
    subgraph score["2. Score"]
        s1["slack: % of processor or memory still free after it, the smaller"]
        s2["spread: % of attempt slots free"]
        s3["total = (slack + spread) / 2 − GPU penalty"]
        s1 --> s3
        s2 --> s3
    end
    score --> tie["3. Highest total; then most preferred labels (locality);<br/>then the lowest machine id"]
    tie --> place(["placement: machine, runner, GPU devices, score"])
```

- **Capacity is committed, not guessed.** A reservation holds processor,
  memory, scratch disk and GPU devices until the attempt is final, not
  until the next heartbeat. For each resource
  `available = max(0, min(allocatable − committed, observed_free − pending))`,
  where `pending` is what running attempts asked for and the last sample
  does not show them using yet. So a burst of placements between two
  samples cannot overbook a machine, and a sample that shows memory in use
  is not counted twice.
- **GPUs are devices, not a count.** A task that needs one gets a named
  device; no two attempts hold the same one. A task that needs no GPU pays
  a small penalty on a machine with free GPUs, so it leaves them for tasks
  that do.
- **Locality only breaks ties.** Preferred labels (`--prefer`) never pull
  work onto a busier machine; they decide between machines that score the
  same. Then the lowest id does, so the same view always gives the same
  answer, whatever order the machines come in.
- **Why is part of the answer.** Every verdict, with the parts of each score
  or the reasons a machine was left out, is returned by
  `GET /api/v1/tasks/{id}`, `paapeos tasks show` and the task's web page.

### The queue

`plan(tasks, view)` places the whole queue in one pass, each placement
counted before the next task is looked at.

- **Three classes**: `interactive`, `normal` (the default) and `batch`. A
  waiting task climbs one class every `aging_seconds` (600), so batch work
  is never starved forever. Within a class, the longest waiting goes first.
- **Backfill**: a small task may use the room a big one cannot use yet.
  When the big one has waited `hold_after_seconds` (900), the machine it
  fits best is **held** for it, and smaller tasks stop filling it.
- **No preemption** and **no recurrence**: nothing running is interrupted
  for something more urgent, and a recurring job is a source that submits
  tasks (with an idempotency key per occurrence, so a repeated trigger does
  not run it twice).

### Two schedulers, one slot

The scheduler only decides. Its decision is written by the use case in one
store transaction that compares the version of the task and of the machine
(compare-and-swap). If anything changed since the view was taken (a
heartbeat, another pass, an operator), the write is refused and the pass
plans again. Two passes, or two servers on one store, can never both win
the same capacity; the acceptance test A2 checks it on both stores.

## When things fail

| What fails | What happens |
|---|---|
| The network between a machine and the server | The agent kills what it runs when its lease runs out and reports `fenced` when it can. The server marks the attempt `uncertain`, waits for the lease and its margin, then follows the retry policy. A late report is refused. (Acceptance test A1.) |
| The agent restarts | A new session and incarnation. What the old start held is settled: a reservation follows the new incarnation, a dispatch never started is abandoned, a running attempt becomes uncertain. |
| The server restarts or crashes | Before it schedules, it reloads the attempts that are not final and moves their deadlines so the time it was down does not count. It waits for each machine's next sample before placing anything there, takes the results agents send again, and fences what an agent holds that the store does not know. A reservation, a dispatch, a running attempt or a result in flight survives, and nothing runs twice against its policy. (Acceptance test A3.) |
| An input was tampered with | The agent refuses before running anything; the task fails. (Acceptance test A4.) |
| No machine can enforce what a task requires | It waits, with that reason. It never runs unenforced. |
| A machine is removed | Its credential is revoked; what it had reserved goes back to the queue, what it ran becomes uncertain. |

## Policy and trust

Submitting a task is remote execution of a command, so:

- Only an operator submits, cancels, retries, enrols, drains, labels or
  removes, and every one of these is audited, accepted or refused.
- Every task names a **profile** (`[pool.profiles.<name>]`) that lists the
  programs or images it may run, the most it may ask for, the runners, the
  secrets it may use and the operator labels a machine must have to run
  it. A free-form command needs a profile that says `free_form = true`.
- **Labels under `self.` are what a machine says of itself** and are never
  trusted for policy: a profile can only require an operator's labels, so a
  machine cannot claim its way into sensitive work.
- **Secrets travel by name** and are resolved on the machine. Values marked
  sensitive never appear in a read, and output is redacted of them on a
  best-effort basis: a value split across writes is caught, but one that
  is encoded, transformed or shorter than four bytes is not.

ADR 10 holds the whole threat model, including what a stolen credential or a
compromised server can do.

## Where the code is

Under `crates/`:

| What | Where |
|---|---|
| Machines, tasks, attempts, the scheduler, capacity, lifecycle, policy | `paapeos-core/src/pool/` |
| The API's bodies and refusals | `paapeos-core/src/api/pool.rs` |
| The ports (`MachineRegistry` and `TaskStore`, together `PoolStore`; `TaskRunner`; `Clock`) | `paapeos-core/src/ports.rs` |
| Use cases, the scheduler's loop, recovery | `paapeos-app/src/pool/` |
| The store (redb and in memory) | `paapeos-store/src/pool.rs` |
| The routes | `paapeos-web/src/routes.rs`, `paapeos-web/src/controllers/pool.rs` |
| The agent | `paapeos-agent` ([reference](../reference/agent.md)) |
| The Kubernetes Job runner | `paapeos-providers/src/kubernetes_jobs/` |
| Artifacts: the port, the store, the agent's upload | `paapeos-core/src/pool/artifact.rs`, `paapeos-store/src/artifacts.rs`, `paapeos-app/src/pool/artifacts.rs`, `paapeos-agent/src/artifacts.rs` |
| The end-to-end and acceptance tests | `paaped/tests/pool_end_to_end.rs`, `paaped/tests/pool_edge_cases.rs` |
