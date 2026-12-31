# 34. Updates: what is installed, what is newer, what is vulnerable, fixed by policy

Date: 2026-12-17. Status: proposed, amended by [ADR 91](0091-packages-and-images.md) (the client of container registries serves the packages too).

## Context

A homelab rots quietly. Images are pulled once and run for a year; a
machine's packages wait for someone to log in; a critical advisory is read
about a month after it was exploited. A phone solves the same problem by
looking for updates on its own, installing them at night and asking the
person only when it must. The owner wants that for the lab: paapeOS keeps
everything it manages patched by itself, bothers people at most once a
month, and is managed from one screen.

The constraints are the premises of the project:

- **Agnostic.** The core names no registry, no cluster, no distribution and
  no advisory database. Each is an adapter behind a port.
- **Nothing mocked.** A screen never says "no vulnerabilities" when the
  truth is "not checked": what was not looked at is said plainly.
- **No outbound call the operator did not turn on.** Registries and advisory
  databases are on the internet; each is a switch, off by default.
- **Safety first.** Changing what runs is the most dangerous thing paapeOS
  does. A failed update must undo itself; a crash of the server in the middle
  must resume or undo, never leave the lab in a state nobody knows.
- **Read and write are separate permissions**, as for restarts (ADR 4) and
  the pool's cluster runner: knowing what is old is harmless, changing it is
  not.

## Decision

### 1. Inventory: what is installed

A neutral read port, `paapeos_core::updates::Inventory`, answers
`InstalledItem`s. An item is named by an `ItemRef {source, kind, scope,
name, part}`, written `kind:source/scope/name[/part]`:

| Kind | What | First adapter |
|---|---|---|
| `image` | one container of a workload: the image reference as declared (registry, repository, tag) and the digest it runs | Kubernetes: Deployments, StatefulSets and DaemonSets with their containers, the digest from the pods' `imageID` |
| `packages` | the packages of one machine: distribution, version, the installed packages, pending security updates, reboot needed | the machine agent (`paapeos-agent`), which reads the system's own package database when it starts and sends it in its registration; the server keeps it under a key of its own, written only when it changed and only while updates are on, never in the machine's record (written on every heartbeat, listed by the pool's API) |
| `paapeos` | paapeOS itself: the server, and each agent's version | the server's build and the pool's registrations |

An item also carries `traits`: `stateful` (it keeps data: a replicated
workload, one with volumes), `database` (the adapter recognised a database:
adapters may know product names, the core does not), `exposed` (reached
from outside the lab, when the adapter can tell; unknown counts as exposed),
and `caution`: `runs_paapeos` for the workload paapeOS itself runs in (its
own pod, or `[updates] self_image`), which only a person updates, since
nothing would be left to put it back; `ordered_start` for a StatefulSet
whose instances start one after the other, which paapeOS never updates,
since a broken version blocks putting the previous one back until a person
removes the stuck instance. A workload keeps data when it has a claim
template or any volume but `configMap`, `secret`, `projected`,
`downwardAPI` and `emptyDir`.

### 2. What is newer: OCI registries

`paapeos_core::updates::Registry` lists an image's tags and resolves a
tag's digest. The first adapter speaks the OCI distribution API
(`/v2/<name>/tags/list`, `HEAD /v2/<name>/manifests/<tag>`) with anonymous
pull tokens (the `WWW-Authenticate: Bearer realm=...` challenge), follows
`Link` pagination, keeps the `ETag` of each answer and sends
`If-None-Match`, and honours `429` with `Retry-After` and the
`RateLimit-Remaining` header by stopping that registry until the time
given. A registry needs credentials only when the operator gives a token
file for it.

**Version rules, per item** (`track`):

- `digest`: the same tag, a newer digest (a rebuilt `1.2` or `latest`);
- `patch` (the default): the newest `x.y.z` with the same `x.y`;
- `minor`: the newest with the same `x`;
- `major`: the newest of all;
- `none`: never propose anything.

Tags are read as versions only when they parse as one (`v1.2.3`, `1.2`,
`1.2.3-alpine` keep their suffix and only compare with the same suffix;
pre-releases are never proposed to a stable tag). A **floating tag**
(`latest`, `stable`, a tag that is not a version) is reported as such, and
the proposal is to **pin it to the digest in use**: the same image, made
reproducible, before anything newer is considered.

### 3. What is vulnerable: advisories

`paapeos_core::updates::Advisories` answers, for a batch of
`(ecosystem, package, version)`, the advisories that affect it, with their
aliases (CVE ids), severity, the versions that fix them and a link. A
second port, `ExploitSignals`, enriches CVE ids with whether they are known
to be exploited and their exploit prediction score.

Sources chosen (free, no account, terms that allow automated use):

- **OSV.dev** (`/v1/querybatch` and `/v1/vulns/{id}`): Apache-2.0 service
  with data under each database's licence (CC-BY 4.0 or public domain for
  the distribution feeds). It covers Debian, Ubuntu, Alpine, Rocky,
  AlmaLinux, the language ecosystems and more, keyed by the same
  `(ecosystem, name, version)` the package databases give, so a
  distribution's own tracker comes through it in one format.
- **CISA Known Exploited Vulnerabilities** catalogue (JSON feed): public
  domain (a U.S. government work), downloaded at most once a day.
- **EPSS** by FIRST (`api.first.org/data/v1/epss`): free, no account,
  usable with attribution.

**Scanning an image's packages.** Two ways were evaluated in Rust:

- *SBOM attestations* attached to an image (in-toto, SPDX or CycloneDX in
  the image index). Exact when present, but few images in a homelab carry
  one, and reading them needs the attestation conventions of each builder.
- *The package database from the layers*: download the image's layers (for
  the platform the item runs) and read `lib/apk/db/installed`,
  `var/lib/dpkg/status` (and `var/lib/dpkg/status.d/` of distroless
  images) and `etc/os-release` from the tar streams, applying whiteouts.
  Works for every Alpine-, Debian- and Ubuntu-based image with no
  cooperation from its builder.

The layer reader is the adapter built (`layers`, behind the
`ImageContents` port), bounded (layers above `max_layer_bytes` and images
above `max_image_bytes` are not read, and say so). SBOM attestations, and
an existing scanner run as a task of the machine pool, are left as further
adapters of the same port.

**What is not covered is said.** Each item carries a `coverage`:
`checked` (with when), `not_checked` (the source is off), `unsupported`
(an image with no package database the reader knows: a static binary on
`scratch`, a distribution OSV does not cover), `too_large`, or `failed`
(with the reason), or `partial` (checked, but the source had more than one
scan reads: every page of OSV is followed, up to ten, and what is listed is
true). Screens show "not checked" and never "no vulnerabilities" for
anything but `checked` with none found. What an image holds is kept by
digest across scans and restarts, and forgotten once no item runs it or
could become it. The same
layer reader takes the libraries of applications where their installers name
them: Python's `*.dist-info/METADATA`, the `package.json` of each package
under `node_modules`, and the list of crates `cargo auditable` puts in an
executable (read with `auditable-info`). They are asked of OSV under
`PyPI`, npm and crates.io, and the coverage says that system packages and
Python, Node and Rust libraries were read. Go, Java and other libraries are
not (no crate was found that reads Go's build information); an image with a
part that could not be read is `partial`.

### 4. What to do, by risk

A pure function of the core, `decide`, turns an item, its candidate, the
advisories the candidate fixes and the item's rule into a `Decision`:

- **Urgent** (an advisory fixed is known exploited, or critical and the item
  is exposed or its exposure unknown, or high with an exploit prediction of
  0.5 or more): applied at the **next quiet night** (`[updates.nights]`,
  02:00 to 05:00 UTC by default).
- **Everything else** waits for the **monthly window** (`[updates.window]`,
  the first Sunday of the month, 03:00 UTC, three hours by default).
- **Never automatic by default**: a major version, a database, a floating
  tag (its pin is proposed), a stateful item without a snapshot, and any
  item whose `auto` is off. These are proposed and wait for a person.

The person's choices on an item (`pin` to the current version, `skip` one
version, `postpone` until a date, `auto` on or off, `track`) are kept per
item and override the configuration's `[[updates.rules]]`, which match items
by a pattern (`image:cluster/db/*`). Everything is the operator's to edit.

### 5. How it is applied

A neutral write port, `Updater`, with `current(item)`, `apply(item,
target)` and `restore(item, previous)`. Its first adapter changes a
Kubernetes workload's container image to **an exact tag plus digest**
(`registry/repo:1.2.4@sha256:...`), with a strategic merge patch on the
Deployment, StatefulSet or DaemonSet, and nothing else.

Its second adapter changes **Docker Compose** services, each an item from
the engine's containers and their labels. A Compose project is its file, so
the file is what changes: the exact text of the image, in the one place that
has it, for the projects `[[updates.compose]]` lists. What the files mean is
asked of `docker compose config`, before and after, rather than read here: no
YAML or Compose crate says what the command itself would do. The service's
hash must be the one its containers were made with, so that an update never
applies an edit somebody had not applied yet. A command that fails puts the
file back, and a crash between the file and the engine reads as neither
version, which restores. The command is given an engine of its own (`engine`),
so the address the inventory reads may stay read-only. An item whose file this
server may not change says so (`file_elsewhere`).

**Where an item is managed.** A workload declared in a git repository and
changed only in the cluster would be undone by the next sync. The operator
declares it (`[[updates.managed]]`: the item pattern, a code forge service,
a repository, a file and a branch); for such an item paapeOS does not touch
the cluster, it **proposes the change**: a branch `paapeos/update-<item>-<version>`
with the file's exact old image reference replaced by the new one, and a
change request, through the `ChangeProposer` port (first adapter: Forgejo
and Gitea). The run ends `proposed`, and the item is up to date when the
cluster runs it.

**Machines** get their security packages through the agent and a root helper
the machine's administrator allowed ([ADR 56](0056-machine-packages.md)): one
machine at a time, so never two control planes together, drained in the pool
first. Packages cannot be put back, so a bad run ends `failed` and stops the
updates.

### 6. Safety

One **run** updates one item. Runs are journaled in the state store, written
before each step:

```
planned → checked → snapshotting → applying → verifying → succeeded
                                       │            └→ restoring → restored
                                       └→ failed (nothing changed)
```

- **Nothing starts when the lab is unhealthy**: a critical alert firing, a
  workload of the item's namespace not rolled out, or the item itself
  unhealthy. Returning to the previous version is the exception: it is what
  a broken lab needs, so neither the lab's health, the item's nor a missing
  snapshot holds it.
  The run is `skipped` with the reason, audited, and tried at the next slot.
- **A snapshot before**, through the `Snapshots` port, when the item is
  stateful and the storage adapter can. A stateful item with no way to
  snapshot is **refused** unless its rule says `without_snapshot = true`.
- **Health after, against health before**: the run records the item's ready
  and desired instances before; after the change it waits (10 minutes by
  default) for the rollout to finish as `kubectl rollout status` judges it
  (the new definition observed, every wanted instance updated, none of the
  old version left, every wanted one available: ready instances of the old
  version count for nothing), then for it to stay so for `settle_seconds`
  (two minutes by default) with no container of the new version restarting.
  Anything worse **restores the previous image**: the reference it had, or,
  for a tag that was not pinned, that tag at the digest it ran, since the
  tag may point at the broken image by then; and waits for that to be
  healthy too. The version put back, or returned from by a person, is
  skipped from then on. Putting back and recovering keep trying, waiting
  longer each time, until the run's deadline: an API server that is not up
  yet after a power cut does not end them as broken.
- **A person's choices win to the last moment**: a pin, skip or
  postponement made while a scan runs is kept, and every update of a night
  or a window is decided again just before it starts. Images are compared
  by what they name (`nginx:1.25` is `docker.io/library/nginx:1.25`).
- **One at a time; a failure stops the window**: after a restored or failed
  run nothing else is applied until the next window (or an operator's
  `resume`), and an alert says so.
- **Every step is audited**: `updates.run.<step>` with the item as target.
- **A crash in the middle resumes or undoes.** At start, `recover` reads
  every run not ended and asks the updater what the item runs now:
  `applying` that finds the target → continues with `verifying`; finds the
  previous → `failed` (it never happened); finds anything else →
  `restoring`. `verifying` → verifies again from the start of the deadline.
  `restoring` → restores again (it is idempotent). `snapshotting` → the
  snapshot is abandoned and the run `failed` with nothing changed. No run
  is left in a state that is not one of these, and each crash point has a
  test.

### 7. Permission

- `[updates] enabled = false` by default: nothing is read, nothing is
  called.
- `enabled = true` is **read-only**: inventory, newer versions and
  advisories, for the sources switched on in `[updates.sources]` (each off
  by default: nothing leaves the server that the operator did not name).
- `apply = true` is the second switch. Without it the screen shows what
  would happen and when, and no action changes anything.
- The cluster's write permission is **a separate opt-in manifest**
  (`deploy/kubernetes/updates.yaml`): a Role per listed namespace allowing
  `patch` on Deployments, StatefulSets and DaemonSets, bound to a service
  account of its own whose token is `[[updates.clusters]] token_file`.
  paapeOS also refuses, before calling, any namespace that the same
  entry's `namespaces` does not list.
- Every action is an operator's, through the action catalog (ADR 23), and
  audited: `updates_scan`, `updates_apply`, `updates_postpone`,
  `updates_skip`, `updates_pin`, `updates_restore`, `updates_auto`,
  `updates_schedule`, `updates_resume`.

### 8. Telling people

One **monthly summary** through the communications port (ADR 18), as a
`digest` after the window: what was updated, what was restored, what waits
for a person. One **immediate message** (an `alert`) only for an exploited
advisory that could not be fixed alone (not automatic, refused, or
restored), keyed so that it is sent once per item and advisory. Nothing
else is sent.

### 9. Screens and surfaces

Blocks built in the use case, like the updates page of a phone: one
sentence ("Everything is up to date", "3 updates on Sunday at 03:00",
"1 update needs you"), the list, then each item's detail (what changes,
which advisories it fixes with a link to each, the newest version beyond
what the rule follows, its history of runs). Release notes are not linked
yet: no registry answer carries them in a form every image follows. Actions are buttons from the catalog. The same
in `paapeos updates ...`, the terminal interface (the screen through
`/api/v1/ui/updates`), the API (`/api/v1/updates/...`) and MCP. English,
Spanish and Portuguese.

## Consequences

- The lab gets a phone-like update loop that is off until the owner turns it
  on, read-only until they turn on applying, and limited to the namespaces
  they list.
- Every outbound source is a separate switch, and each is called from the
  server only: OSV receives package names and versions (never addresses or
  host names), the registries receive the repositories pulled anyway, KEV
  is a file, EPSS receives CVE ids.
- Reading an image's layers downloads them; the limits keep that bounded,
  and a cache keyed by digest reads each image once.
- Machines' packages are reported and checked against advisories. Where the
  machine's administrator did not allow the helper of
  [ADR 56](0056-machine-packages.md), such an item waits for a person
  (`no_updater`), and an exploited advisory on it is an alert.
- Exposure is not told by any adapter yet, so "critical and exposed" is
  "critical" until one does.
- What is shown read-only is what would happen once applying is on: an
  item a listed namespace or a managed pattern covers is shown with its
  slot, not as a person's.
- Snapshots have one adapter, CSI `VolumeSnapshot`s of a cluster's claims
  (on for each `[[updates.clusters]]` entry unless `snapshots = false`): the
  image changes once every claim has a ready one, within `health_minutes`,
  and a volume that is no claim refuses the run by name. A snapshot that
  fails ends the run `failed`, unless the item's rule says
  `without_snapshot = true`. The three newest sets of an item are kept.
  Restoring one stays a person's act, since it throws away what was written
  since. It speaks to the API server itself: the `kube` crate needs a newer
  Rust than the project's. Where nothing can snapshot an item, it is refused
  unless its rule allows it.
- The journal lives in the state store, so `[state] path` is needed for the
  crash guarantees; without it the server warns at start, as for the pool
  and the outbox.

## Alternatives

- **Run an existing scanner (Trivy, Grype) as a sidecar.** Mature and
  wide, but a Go binary next to a Rust product, its own database download
  and its own network calls; it remains possible as a pool task behind the
  `ImageContents` port.
- **Renovate on the operator's git repository.** It updates what is
  declared in git, which the `managed` path does too, but knows nothing of
  what runs, of health or of rollback, and is a JavaScript service.
- **Change the image tag only** (no digest). A tag can be moved by its
  publisher; the digest makes what runs exactly what was checked.
- **Apply in the cluster even when git manages the item.** Simpler, and the
  next sync would undo it silently: a drift is worse than a proposal.
- **Roll forward instead of back on a failed health check.** The newest
  version may be the cause; the previous one ran.

## Defaults chosen without asking

Recorded here, each the owner's to change: off by default, read-only by
default, every source off by default; `patch` tracking; the monthly window
on the first Sunday at 03:00 UTC for three hours; quiet nights 02:00 to
05:00 UTC; urgent = known exploited, or critical and exposed (unknown counts
as exposed), or high with an exploit prediction of at least 0.5; majors,
databases, floating tags and stateful items without a snapshot never
automatic; ten minutes for health after a change, then two minutes of
settling; a failure stops the
window; a scan every six hours; layers above 512 MiB and images above
2 GiB not read; KEV downloaded at most once a day; times in UTC.
