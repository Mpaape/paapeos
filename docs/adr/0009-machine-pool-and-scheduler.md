# 9. A pool of machines, tasks with attempts, and a scheduler of our own

Date: 2026-12-15. Status: proposed.

## Context

paapeOS reads a homelab; the next step is to run work on it: builds,
conversions, batch jobs, model runs. The machines of a homelab differ in
architecture (amd64, arm64), system (Linux, macOS, Windows), processors,
memory, scratch disk and GPUs. Some sit in a container cluster; many
(laptops, a NAS, a desktop with a GPU) never will, and some are behind NAT.
Today work goes where someone types it. That does not scale, and it is how a
job lands on the one machine that was busy.

The core may not name a product or a transport (ADR 3), and nothing on a
screen may be simulated. A design review found the failure modes a naive
pool has: two scheduling passes booking the same free slot; a network
partition that runs a task twice; a server restart that loses a task or
leaves capacity reserved forever; a heartbeat that renews a capacity
sample that is already stale; a GPU counted, not named, and handed to two
tasks; a free-form command running wherever a machine claims a label. Its
contracts are binding, and this record carries them.

## Decision

### The pool lives in the core

`paapeos_core::pool` holds the pool as pure code, and the use cases and
stores follow it:

- A **machine** has an id, a name, a **physical identity**, an origin
  (`agent` or `cluster`), architecture, system, processors, memory, scratch
  disk, GPUs (each with a device id), labels, the runners it offers with
  the limits each can enforce, what it lends to the pool (`allocatable`),
  an optional shared-storage group, its last load **sample**, an operator
  **drain** flag, an **incarnation** and a version.
- A **task** is what an operator asked for: a name, a kind, a profile, a
  spec (`process` with command, arguments, environment and working
  directory, or `container` with an image), immutable inputs,
  requirements, a retry policy, a priority, `max_attempts` and an optional
  idempotency key.
- An **attempt** is one try at a task on one machine: a generation (1, 2,
  ...), the machine and its incarnation, the capacity it holds, the score
  that placed it, its deadlines and how it ended.
- The pool is off by default (`[pool] enabled = false`).

A task never names a machine. It declares what it needs, machines announce
what they have and how busy they are, and the scheduler chooses.

### A task is not an attempt

- Only the **current** attempt of a task is heard. Every call about an
  attempt names task, generation, machine and incarnation; logs, results
  and artifacts from anything else are refused and audited.
- An agent runs an attempt only after the server accepted its start. A
  reserved or dispatched attempt that times out was never started: it is
  `abandoned`, and the task goes back to the queue in its old place,
  whatever its policy. A dispatched attempt the agent still prepares is
  kept by every heartbeat that names it, however long its inputs take.
- A running attempt holds a **lease** that every heartbeat renews. When the
  server stops hearing from the machine, the attempt becomes `uncertain`,
  never `failed`. The agent fences itself when it cannot renew: it kills
  the process group and reports `fenced`, never success (ADR 10).
- Only when the lease and a margin after it have passed is an uncertain
  attempt `expired`. A task with `retry = "idempotent"` is then queued
  again; one with `retry = "never"` (the default) stops at
  `attempt_uncertain` and waits for an operator, who retries or cancels it.
  It never runs again by itself. Likewise an attempt that ran and failed is
  tried again only for an `idempotent` task with attempts left.
- A refusal by the machine (an input that did not match its digest) fails
  the task; a refusal because the machine lacked something (a runner, a
  limit, an input it could not fetch, a secret) sends it back to the queue,
  and the task remembers it: the scheduler does not give it to that
  machine again while its agent is at the same start, for ten minutes at
  most (`Reason::Refused`). So the task goes to another machine, or waits
  in the queue saying why, instead of returning to the same machine until
  its attempts run out. The cluster runner fetches no inputs, so a task
  with inputs never goes to it.
- Task states: `queued`, `reserved`, `dispatched`, `running`, `uncertain`,
  `cancelling`, `attempt_uncertain`, and the final `succeeded`, `failed`,
  `attempts_exhausted`, `cancelled`, `cancel_uncertain`. Attempt states:
  `reserved`, `dispatched`, `running`, `uncertain`, and the final
  `succeeded`, `failed`, `refused`, `fenced`, `expired`, `cancelled`,
  `abandoned`. Every transition is a pure function
  (`paapeos_core::pool::lifecycle`).
- `max_attempts` bounds the attempts that **started** (the task's `runs`):
  an attempt given up or refused before it started uses none of them, so
  an agent that restarts, a laptop that sleeps or a lost answer never use
  up a task that did not run. Every attempt, started or not, still has its
  own generation, and a task is out of attempts after 100 generations in
  all (`limits::GENERATIONS_MAX`). Outputs and artifacts belong to an
  attempt, never to a task.
- Submitting again with the same idempotency key, by the same submitter,
  returns the task the first submit created; the same key with a different
  request is refused.
- Cancelling a task that waits, or whose attempt was not handed out, ends
  it at once. One whose attempt was handed out waits for the machine to
  confirm (`cancelling`), and ends `cancel_uncertain` if the machine is
  never heard from again; one that waits after an uncertain attempt ends
  `cancel_uncertain` at once, because nobody knows what ran.

### Capacity is committed, not guessed

- A commitment (processor, memory, scratch disk, GPU devices) lasts from
  the reservation until the attempt is final, not until the next sample.
- For each resource, `available = max(0, min(allocatable - committed,
  observed_free - pending))`, where `pending` is what running attempts asked
  for and the last sample does not show them using yet.
- Samples carry an increasing sequence number; an older one is ignored. A
  machine without a fresh sample is `stale`, and one not heard for longer is
  `offline`; neither takes work. Drain is the operator's, separate from
  connectivity: a draining machine finishes what it runs and takes nothing
  new, and stays draining through a restart.
- GPUs are reserved by device id, never by count.
- A reservation writes the task, the new attempt and the machine in one
  transaction that compares each one's version (compare-and-swap). Two
  passes, or two schedulers, working from the same view can never both win.
  A reservation that takes scratch disk of a storage group also moves every
  other member of the group, whose free space it takes too, so two
  reservations on two members cannot both win either.
- One machine per physical identity: enrolling the same identity again
  keeps the machine's id, gives it a new incarnation and a new credential,
  keeps its drain and drops the labels an operator gave it. It never makes a
  twin, and it needs proof (the machine's credential, or a token made for
  it; ADR 10).

### Limits and policy

- A task's architecture and system are compared with what the runner that
  would run it runs on: a runner may announce a platform of its own (a
  container engine that runs Linux in a virtual machine on macOS or
  Windows); without one, it is the machine's.
- Each runner announces which limits it can enforce (processor, memory,
  disk, time, network). A task with `isolation = "required"` only goes to a
  runner that enforces every limit it asks for; with no such machine it
  waits, with that reason. It never runs unenforced. `best_effort` is the
  default. No network is never best effort: a task that must have none
  goes only to a runner that cuts it, whatever its isolation.
- Scratch disk is scheduled. Machines that share storage name a
  shared-storage group, whose free space is counted once.
- `[pool.profiles.<name>]` is the operator's policy: allowed commands, or
  images (exact, or a prefix ending in `*`), whether free-form commands are
  allowed, runners, maximum resources, GPUs and time, the machine labels a
  task gets, the secrets it may use, and forced isolation or network. A
  task names a profile; without one that allows it, a free-form command is
  refused.
- Labels under `self.` are announced by the machine and are not trusted for
  policy: a profile can only require operator labels. Tools are announced
  as `self.tool.<name>` labels (`self.tool.cargo = "1.100"`).
- Secrets travel by reference and are resolved on the machine. Values
  marked sensitive never appear in the read API, and logs are redacted on a
  best-effort basis (a secret split across chunks or encoded is not
  caught); the documentation says so.

### Inputs travel with the task

- Inputs are immutable and content-addressed: a bundle with a SHA-256
  digest, or a git URL with a full commit id. The agent checks the digest
  before it runs anything and refuses on a mismatch.
- Every attempt gets its own scratch directory, removed afterwards.
- A task that waits says why: the API returns, for every machine, the
  reasons it was left out or the parts of its score.

### The scheduler is a pure function

`schedule(task, view)` takes a task and a view of the pool (machines,
what holds capacity, the time, the timing, when reconciliation ended) and
returns a placement or, for every machine, why not. It does no I/O and
reads no clock.

- It **filters**: online and reconciled, not draining, architecture,
  system, a runner for the spec (and, for `required` isolation, every
  limit), required labels, then processor, memory, scratch disk, attempt
  slots and GPU devices after every commitment.
- It **scores** what is left by the slack a machine keeps and how few
  attempts it runs, with a penalty for taking a machine's GPUs with a task
  that needs none. Preferred labels (data locality) only break ties; then
  the lowest id does. The same input gives the same answer, and the score's
  parts are part of the answer.
- `plan(tasks, view)` places a queue in one pass. Three classes,
  `interactive`, `normal` and `batch`, each climbing one class for every
  `aging_seconds` it waits. Every placement counts before the next task is
  looked at. Small tasks fill the gaps a big one cannot use (backfill) until
  it has waited `hold_after_seconds`; then the machine it fits best is held
  for it. There is no preemption, and no recurrence: a recurring source
  submits tasks.

### The orchestrator is a means

The scheduler decides; an executor only runs what it is given. The agent
(ADR 10) is the executor that works everywhere. A cluster can also execute,
through the `TaskRunner` port: its nodes appear as machines of origin
`cluster`, and the adapter pins each attempt to the chosen node with a
required constraint (never a preference), never retries on its own
(`backoffLimit: 0` for a Kubernetes Job), and reports every attempt it knows,
so the server reconciles them.

The first such adapter runs attempts as Kubernetes Jobs (`[pool.kubernetes]`,
off by default; `paapeos-providers::kubernetes_jobs`, over the same HTTP
client as the read-only adapter, without a Kubernetes library). The rules it
keeps, so that an attempt on a node is held to the same contract as one an
agent runs:

- **One machine per host.** A node's physical identity is the hash the
  agent derives from the system's machine id, read from the node's status,
  so a host that runs the agent and is a node is one machine with both
  runners (matched by identity only: a name is anyone's to give, and a node
  joined to another host by its name would lend that host's capacity to
  attempts pinned to the node; a node whose name is taken joins as
  `<node>-node`); its load then comes from its
  agent's heartbeats. Only the server's runner gives a machine the `cluster`
  runner or labels under `self.cluster.` (the node's name, which attempts
  are pinned to): an agent that announces either is refused, so it cannot
  steer the server's attempts to another node.
- **The server controls the attempts.** An attempt the server runs is given
  incarnation 0, which no agent has, so an agent on the same host never
  fetches, renews or settles it. It is marked running in one transaction
  with its task *before* the runner is asked, so whatever the cluster may
  have started is never taken for an attempt that never ran. The Job is
  created suspended and released only once its Secret is in place; one that
  cannot be prepared is deleted, and the attempt ends as refused (nothing
  ran) and the task keeps its place in the queue.
- **The lease, enforced by the cluster.** The Job's `activeDeadlineSeconds`
  is the attempt's lease, pushed one lease ahead only while the server lists
  it and never past the task's own limit, measured on the API server's
  clock. A server that stops following it (down, or cut off from the
  cluster) has its Jobs stopped by the cluster before its own leases run
  out, as an agent kills an attempt it cannot renew. The server renews its
  leases only while the node is reported ready, so a node that stops
  answering is a machine that stops sending heartbeats.
- **Reconcile before placing.** Every pass lists every Job and pod of the
  runner, pending ones included, and before anything is handed out stops
  what is not current, cancelled, uncertain or pending longer than
  `pending_seconds`; records what ended with its output, redacted; and ends
  as fenced what it no longer lists. An outcome is taken only when it is
  certain: a pod the node refused at admission is refused, a Job the cluster
  stopped at its deadline is failed only when the task's own time ran out,
  and every other doubt is fenced, so the retry policy decides. A
  reservation is released only once its Job is gone. The composition root
  makes one pass after the recovery and before the scheduler's first.
- **Capacity.** A node offers its allocatable resources minus what its
  other pods request or, when the metrics API says the node uses more, what
  it uses; requests equal limits, so the node admits an attempt for what was
  reserved and holds it to that. A cordoned node, or one with a taint the
  configured tolerations do not tolerate, offers nothing; one that is not
  ready is left out.
- **What it enforces.** Processors, memory, scratch disk and time; not the
  network, so a task that requires its limits enforced and asks for no
  network is never placed on a node. GPUs are the node's extended resources,
  counted, and the cluster picks the device. Tasks with inputs are refused
  (the agent verifies inputs; the cluster cannot), and so are secrets
  without the operator's Secret: such a refusal sends the task back to the
  queue, so a profile's `runners` should keep them off the cluster.
- **Least privilege, opt in.** The permissions are in
  `deploy/kubernetes/pool-jobs.yaml`, not in the default deployment: Jobs,
  pods and Secrets in one namespace for the pool, one named Secret to read,
  and the nodes and pods of the cluster to list.

### Restart and storage

- After a restart the server reconciles before it schedules: it reloads the
  attempts that are not final, moves their deadlines so the time it was down
  does not count against them, waits for each machine's next sample, takes
  the results agents send again, and fences what an agent holds and the
  store does not know.
- The store keeps machines, enrolment tokens (by hash), machine credentials
  (by hash), tasks, attempts and bounded task output in the same redb file
  as the rest of the state, in tables of their own. Each call is one
  transaction. A file from 0.9 gains the tables when opened; a file from a
  newer schema is refused. The in-memory store runs the same logic.
- Timings live in `[pool.timing]`: heartbeat 10 s, lease 45 s, margin 30 s,
  stale after 35 s, offline after 120 s, reservation 120 s, dispatch 60 s,
  long poll 25 s, aging 600 s, hold after 900 s. The configuration refuses
  timings that break the rules between them (a lease of at least two
  heartbeats, a long poll shorter than the lease).

The tests that keep these promises: A1 (partition), A2 (double booking, run
against both stores), A3 (restart at each crash point, with the redb file
reopened), A4 on the server side (a refused input fails the task), and one
test per edge case of the review.

### Amendment: batteries and phones

A sample may carry the machine's power (charge, external power, battery
temperature, throttling), and a registration says whether the machine is a
phone, as its operator told the agent: there is no guessing from the
hardware. `[pool.power]` filters a machine out for new tasks; nothing is
preempted. By default it rules phones alone, so that laptops that take work
today still do. A limit a machine went past is remembered on the machine
until it is left by a margin, which keeps the scheduler a pure function. A
profile's `phones` (`never` by default) is written into the task's
requirements when it is admitted, so the scheduler knows no profile.

## Consequences

- Any machine that can run the agent joins the pool, whatever cluster it is
  or is not in; work goes where it fits, and the API says why.
- A partition, a restart or a race costs time, never a second run of a
  task that did not allow one. The price: a `never` task whose machine
  vanished waits for a person.
- The scheduler's quality is testable without a cluster, a network or a
  clock, and a cluster can be swapped for another executor.
- paapeOS now holds remote execution. The access rules and the threat model
  are in ADR 10, and the pool stays off until an operator turns it on.
- Some work is left for later: preemption, quotas per person, artifacts
  beyond logs, and a shared compile cache (a how-to guide, not a feature).
  Artifacts came with [ADR 29](0029-studio.md): files a task leaves in a
  directory it names, sent by the agent and fenced like its output.

## Alternatives

- **Let Kubernetes (or Nomad, Slurm, HTCondor) schedule.** Not every
  machine can join a cluster (a Windows desktop, a laptop behind NAT), the
  core would name a product, and the failure modes above would depend on
  each one's settings. A cluster stays available as an executor.
- **Requeue a task whose machine was lost** (the first design's `lost`
  state). It runs non-idempotent work twice after every partition; removed.
- **Count GPUs.** Two tasks can then get the same device.
- **Trust the last sample alone.** A burst of reservations between two
  samples overbooks; commitments are why they are kept until the end.
- **Weigh data locality in the score.** It pulls work to a busy machine
  that holds the data; as a tie-break it costs nothing.
- **Push work to agents.** Needs every machine reachable from the server
  (ADR 10).
