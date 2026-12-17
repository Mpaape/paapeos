# 24. Workloads in neutral words, from several sources, with their diagnosis

Date: 2026-12-17. Status: proposed

## Context

Until 0.10 paapeOS knew one source of workloads at a time, and spoke its
language: a workload was `namespace/name` with a `Deployment`,
`StatefulSet` or `DaemonSet` kind, restarts were allowed per namespace
(`[actions] restart_namespaces`), and the registry refused a second
service that provides the cluster, the machines, the checks, the alerts or
the volumes. A homelab often has more than one of each: a cluster and a
container engine on a storage box, two alert managers, two metrics
systems. And when a service broke, paapeOS said "0/1 ready" and nothing
else: finding out why meant leaving it for `kubectl describe` or
`docker logs`.

The core must not name a product (premise 2), every screen shows real data
(premise 6), and what services write is data, never instructions, for
people and for agents (ADR 8, the untrusted marking of 0.10).

## Decision

**A workload is named by an opaque reference** `WorkloadRef {source,
scope, name}`: `source` is the `[[services]]` id that reports it, `scope`
and `name` are that source's own (a Kubernetes namespace, a Compose
project). Only its adapter reads them; the core checks that each part is a
plain name (letters, digits, `-`, `_`, `.`, not starting with `.` or `-`),
so no part can change a path, and the adapter checks its own rules on top.
It is written `source/scope/name` and its screen is
`/workloads/{source}/{scope}/{name}`.

**Its kind is one of a few neutral categories**: `service`
(interchangeable replicas), `replicated` (replicas with an identity and
storage of their own), `per_machine` (one copy on each machine), `unit`
(one process or container on one machine) and `virtual_machine`. The
older Kubernetes names are still read, so a client or a body of 0.9 keeps
working. **What can be done to it is the list of verbs its adapter
declares** (`restart`, `diagnose`, `logs`): a screen offers only those, and
a source without a restart port cannot be asked to restart.

**Restarts are allowed per source**: `[actions.allowed_scopes]` maps a
service id to the scopes an operator may restart there. The older
`restart_namespaces` is still read and applies to every source, as it did
when there was one; `paaped --check` and the start-up log warn about it,
and about an allowed source that runs no workloads. A restart that names
no source goes to the only service that can restart, and is refused when
there are several.

**Several services may provide the same infrastructure part.** The
providers carry the id of their service (`Sourced`), the use cases ask
each one under the time limit and join the answers (`section::join`): the
part is ready with every ready source's items when one answered, failed
only when all failed (naming each), and every aggregate carries `sources`,
how each source did. A source that fails while others answer is a notice
on its screen and an attention item, never a blank part. Only the vault
stays one per installation.

**Diagnosis is a read port**, `WorkloadDiagnostics`: `diagnose` gives the
instances with their phase, readiness, restarts, last end and a neutral
reason (`crash_loop`, `out_of_memory`, `image`, `volume`, `other`), and the
recent events; `logs` gives the last lines of each instance within
`LogLimits`, which the adapter passes on to its source so less is read,
not only less shown. The use cases clamp the limits (1000 lines per
instance, 256 KiB, one day, 10 instances, 4 KiB per line), clean every
text of control and direction characters, keep the newest 50 events, and
redact what looks like a secret in log lines before they leave the
server. Any reader may see a diagnosis; only an operator reads logs, every
read is audited as `workload.logs` (and not done when it cannot be) and
counts against the caller's actions per minute. The overview diagnoses up
to five unhealthy workloads and turns a known reason into an attention
item that points at the workload's screen and at the suggested action.

Reasons, event messages and log lines are **outside text**: escaped on
the web page, marked `untrusted` by the MCP tools, shown with control
characters escaped by the command line.

A workload also carries its **rollout** when the source says (instances
updated to its latest definition, and whether the source has seen that
definition): the action catalog's restart (ADR 23) ends once every
instance is ready *and* updated and the new generation is observed, so
the old instances, still ready right after the restart was accepted, are
not taken for its end. A source that says nothing of it is judged on
readiness alone, as before.

The Kubernetes adapter is the first source of diagnosis (pods by the
workload's selector, their container states, the events of the workload
and of its pods, `pods/log`); a **read-only Docker Engine adapter** is the
second, to prove the port is neutral: a container is a `unit` scoped by
its Compose project, with `diagnose` and `logs` as its only verbs.

## Consequences

- One cluster, one container engine and one hypervisor can be shown side
  by side; adding a source of workloads is one adapter, and no screen,
  route or tool changes.
- The wire changes: `Workload` has `source`, `scope`, a neutral `kind` and
  `verbs` instead of `namespace` and a Kubernetes kind; a restart body is
  `{source, scope, kind, name}`. Older bodies and answers are still read,
  but a client that compares `kind` with `"Deployment"` must learn the new
  words, and the audit target of a restart is now `service
  cluster/web/site`.
- The overview asks for up to five diagnoses per load: a few more calls to
  the sources of unhealthy workloads, cached as the rest of the overview.
- The redaction is a heuristic: it hides the usual shapes of secrets, not
  every secret a program can print. Logs stay an operator's, and audited.
- Reading logs on the web page is a link, not part of a page view, so a
  refresh neither reads logs again nor spends the operator's actions.
- The Docker adapter reads the Engine API over HTTP; the Unix socket needs
  a socket proxy in front of it for now.

## Alternatives

- **Keep Kubernetes words and map other sources onto them** (a container
  as a `Deployment` in a fake namespace): no change on the wire, but every
  new source would lie about what it runs, and agents would act on the
  lie.
- **Free-form kinds** (each adapter names its own): no translation and no
  safe default for actions; the screen would have to know every product.
- **A second registry slot per capability** ("a second cluster"): it
  removes the refusal for two sources but not for three, and leaves the
  use cases unable to say which one failed.
- **Logs on every page view**: simpler, but each refresh would read and
  audit logs and spend the operator's action budget; a link keeps reading
  logs a deliberate act.
- **Sending logs as they are and leaving redaction to front ends**: each
  front end would redact differently, and an agent would read the secret
  before any front end could hide it.
