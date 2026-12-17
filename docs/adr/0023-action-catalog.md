# 23. One action catalog, one execution path, operations that can be asked

Date: 2026-12-17. Status: proposed.

## Context

Every surface kept its own list of actions. The MCP server had a fixed
array of tools (`restart_workload` and ten tools for apps, notifications and
messages), the command line had one subcommand per action, the screens had a
`Command` enum, and the pool's actions were not MCP tools at all. A client
built today could not show an action a server offers tomorrow: an action an
operator granted to an installed app, or a new native one, needed a new
build of every client.

Each surface also answered a refusal its own way (`{"error"}`, a pool
refusal `{kind, message}`, an app refusal with its field, an MCP text), so a
client could not act on "too many, wait 40 s" or "turn on `[pool]`" without
reading English.

And an action whose call timed out left its caller blind. A restart is
asked of the cluster and then takes minutes to roll; an agent whose HTTP
call gave up after 30 s could not tell whether it had happened, and sending
it again restarted the workload twice.

## Decision

**One catalog.** Every action is described once, as an `ActionSpec` in the
core (`paapeos_core::api::actions`): its id, title and description, its
parameters with the `ParamKind` of app manifests (`string`, `integer`,
`boolean`, `choice`) and one more, `object`, with a JSON Schema, for the
native actions that take a structured value (a task's spec, an app's
grants; refused in a manifest), the least role that may run it, its
confirmation question, whether it is destructive, whether it can be tried
(`dry_run`) and whether it is followed after it returns. The catalog is the
native actions of the modules that are on, then the actions operators
granted to enabled apps (`app.<app>.<action>`). `GET /api/v1/actions` serves
it; `Command::Call { id, arguments }` (additive) lets a screen carry any of
them; the MCP action tools and `paapeos actions` are generated from it.
`Command::action_id` names the action of every command a screen can carry,
and a test fails when one has no spec; another fails when an action is
neither an MCP tool nor in the MCP's explicit list of exceptions
(`pool_enrol`: it hands out a secret meant for a machine), or a tool that
changes something is no action. Every tool name of 0.9 still answers.
The one exception is the pair that issues and revokes the credentials of
programs (ADR 22): they belong to authentication, which the catalog does
not reach, and are written by hand beside the generated tools.

**One execution path.** `Service::call` runs every action, whoever asks
(`POST /api/v1/actions/{id}`, the old `POST /api/v1/actions/restart` and
the Infra button, `POST /api/v1/commands`, MCP, the command line):

1. look the action up and check its arguments against the spec (a native
   action's; an app's checks its own and audits a refusal);
2. a dry run checks the caller's role and answers what would happen, storing
   and recording nothing: for `pool_submit`, the scheduler's pure `plan`
   over the machines and queue as they are, with the request queued last,
   answers the machine it would choose and every verdict;
3. otherwise write an `Operation` down (`requested`, `op-` and 64 random
   bits), or answer the one the caller's `Idempotency-Key` started, so the
   action runs once however many times it is sent (atomically: two calls
   with one key at once start one operation). The same key for another call
   is `idempotency_conflict`; a key whose call was refused, with nothing
   changed, is released so the caller can send it again after waiting;
4. run the use case inside the operation. The use cases keep their own role
   checks, throttles and audit, unchanged; the catalog adds no check of its
   own on top of a run and takes none away. Every audit event written while
   the operation runs carries its id (`AuditEvent.operation`): the catalog
   runs the use case in a task-local scope, and the audit log handed to the
   use cases is wrapped so that it adds the id. No use case knows about
   operations;
5. follow an action that goes on after it returned. A restart is `running`
   once the cluster accepted it, and `succeeded` only when a later look at
   the workload finds `ready == desired` (every 3 s, the first look after
   3 s); `failed` when that has not happened in 10 minutes; `uncertain` when
   nothing can read the cluster. The end is audited as
   `workload.restart.ready`, with the operation's id.

`GET /api/v1/operations/{id}` and the MCP `operations` tool answer where an
operation stands, to the caller who started it only (an operation may hold
what an action answered for its caller alone; a secret an action hands out
once is kept out of it).

**One error envelope.** Every refusal of the catalog's routes, of the MCP
action tools and of `paapeos actions` is
`{kind, message, hint, retry_after?, needs?, docs?}`, with `error` repeating
`message` for older clients. Its kinds are listed in
`docs/reference/errors.md`, and a test fails when a kind is not documented
there, or when a refusal kind of the pool, the apps or the communications
layer maps to none of them.

**Reads take arguments.** The MCP `events` tool takes `after` and `limit`
and answers `next`; `actions` and `operations` are new read tools.

## Consequences

- An action granted to an app today is a button, an MCP tool and a command
  today, on clients built before it existed. An app's label, confirmation
  and parameter labels are its own words: they stay out of the MCP tool
  list (a tool injected into a model's context is read as instructions),
  and are read, marked untrusted, through the `actions` tool.
- An agent whose call timed out asks the operation, or sends the same
  `idempotency_key`, instead of restarting twice.
- Role checks, throttles, CSRF and audit are what they were on every path,
  and tests prove it on the new routes: a session without its CSRF token, a
  viewer, a machine's credential and an eleventh restart in a minute are
  refused, and the refusal is audited where it was before. A dry run is
  not audited: it changes nothing.
- Operations are kept in memory, for a day after they end (at most 10 000),
  and not across a restart of the server: the audit log, where every event
  of a run carries the operation's id, is the durable record. A durable
  store of operations is left for later.
- "Ready equals desired" is what the workload port says today. A look right
  after the cluster accepted a restart could still see the old replicas all
  ready; the first look waits an interval for that reason, and a finer test
  (replicas updated, the generation observed) needs the workload port to
  grow, which belongs to the work on neutral workloads. It did, in
  [ADR 24](0024-neutral-workloads.md): a workload carries its `rollout`
  when the source says, and a restart ends once every replica is ready,
  updated and the new generation observed.
- The MCP answers of the action tools change shape a little: they keep the
  fields they had (the audit event of a restart, the app installed...) and
  add `operation`, `replayed` and the `untrusted` note; wrong arguments are
  an answer with `isError` and the envelope, no longer a protocol error.

## Alternatives

- **Keep each surface's list, and test that they agree.** It keeps the
  drift visible but does not let a client built today run tomorrow's
  action, and still answers refusals four ways.
- **Write the operation id into every use case.** Each would take an
  operation argument and put it in its events; the task-local scope and the
  wrapped audit log give the same events without touching the use cases.
- **One generic MCP tool `call_action {id, arguments}`.** Smaller lists,
  but a model chooses tools by their schemas; one tool per action keeps the
  arguments typed and the destructive ones marked.
- **Store operations in the database now.** Safer across a restart of the
  server, but it is a new table, a port and two stores for what the audit
  log already records durably; it can come when a client needs it.
