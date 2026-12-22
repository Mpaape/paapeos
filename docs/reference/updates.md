# Updates

What paapeOS knows about what is installed, what is newer and what is
vulnerable, and how it applies updates. The design is
[ADR 34](../adr/0034-updates.md); setting it up is
[Keep the lab patched](../how-to/keep-the-lab-patched.md).
Apps and programs get their newer versions from an index, one JSON file:
[the update index](update-index.md) ([ADR 59](../adr/0059-updates-of-apps-and-programs.md)).

## Items

An item is one thing that can be updated, written
`kind:source/scope/name[/part]`:

| Kind | Example | What | From |
|---|---|---|---|
| `image` | `image:cluster/web/site/app` | the image of one container of a workload | each `[[services]]` of adapter `kubernetes`: Deployments, StatefulSets and DaemonSets, with the digest their pods run |
| `packages` | `packages:pool/machines/nas` | the system packages of one machine of the pool | the machine's agent, read from `os-release` and the dpkg or apk database when the agent starts, and again with the pending updates when the database changes and once a day |
| `paapeos` | `paapeos:paapeos/server/paaped` | this server | the server's own version; newer ones from `[updates] self_image` |

Traits an adapter tells: `stateful` (a StatefulSet, or a workload with any
volume but `configMap`, `secret`, `projected`, `downwardAPI` and
`emptyDir`), `database` (the image's repository is a well-known
database's), `exposed` (not told by any adapter yet: unknown counts as
exposed) and `caution`: `runs_paapeos` (the workload paapeOS runs in, by
its own pod or `[updates] self_image`: only a person updates it) or
`ordered_start` (a StatefulSet whose `podManagementPolicy` is not
`Parallel`: never updated by paapeOS).

The agent asks the package manager what it would update, without root and
changing nothing: `apt-get -s dist-upgrade` on Debian and Ubuntu, where an
update from a security archive counts as a security one, and `apk version` on
Alpine, which marks none, so advisories decide there. The answer is only as
new as the package lists, which `apt-get update` or `apk update` refreshes
with root: the report says when that was (`lists_refreshed_at`, `0` when
unknown). The agent does not refresh them. `can_apply` in the report says
whether the machine's administrator lets paapeOS install them.

A machine's package report is kept under a key of its own in the state
store, written only when it changed and only while `[updates]` is on; it is
never part of the machine's record or of `GET /api/v1/pool/machines`.

## Versions

`track` (per item, from `[[updates.rules]]` or a person's choice):

| Track | Offers |
|---|---|
| `digest` | the same tag, rebuilt (a newer digest) |
| `patch` (default) | the newest `x.y.z` with the same `x.y` |
| `minor` | the newest with the same `x` |
| `major` | the newest of all |
| `none` | nothing |

A tag is a version when it is one to four numbers, with an optional leading
`v` and an optional `-suffix`. A suffix that starts with `alpha`, `beta`,
`rc`, `pre`, `dev`, `preview`, `snapshot` or `nightly` is a pre-release and
is never offered to a stable tag; any other suffix is a variant (`alpine`,
`bookworm`), compared only with the same variant. Tags compare only with
tags of the same number of numbers and the same `v`. A tag that is not a
version (`latest`) is floating: the offer is to pin it to the digest it
runs. Every update is written as an exact tag and digest.

## Coverage

What `coverage` says about an item's vulnerabilities:

| State | Means |
|---|---|
| `checked` | its system packages were checked (`scope: os_packages`); libraries inside applications are not read yet |
| `not_checked` | the source that would check it is off |
| `unsupported` | nothing this build reads can tell: no package database (a static image), a system OSV does not cover, or a digest it does not know |
| `too_large` | the image is above `[updates.limits]` |
| `failed` | checking failed, with the reason |
| `partial` | checked, but the source had more than one scan reads (more than ten pages of one package, or 2000 advisories): what is listed is true, and there may be more |

Only `checked` with no advisory means "none known". What an image holds
is kept by digest (`updates.contents/<digest>` in the state store) and read
once; it is forgotten when no item runs or could become that digest.

Systems OSV is asked about: Debian, Ubuntu, Alpine, Rocky Linux and
AlmaLinux, by `os-release` `ID` and `VERSION_ID`.

## Decisions

| `when` | `why` |
|---|---|
| `tonight` (the next quiet night) | `exploited` (known exploited, CISA KEV), `critical_exposed` (critical, exposed or exposure unknown), `likely_exploited` (high, EPSS ≥ 0.5) |
| `window` (the next monthly window) | `routine`, or `managed` (proposed in git then) |
| `manual` (a person) | `major`, `database`, `floating`, `no_snapshot`, `auto_off`, `no_updater`, `runs_paapeos`, `ordered_start` |
| `held` | `pinned`, `skipped`, `postponed` |
| `up_to_date` | `up_to_date` |

Read in this order: a person's choices, then what is never automatic,
then risk. `urgent` is set whenever an advisory the update fixes is urgent,
even when the update waits for a person.

## Runs

A run updates one item, journaled in the state store before each step.

| State | Ended | Means |
|---|---|---|
| `planned` | | written, nothing done |
| `checked` | | the lab and the item were healthy |
| `snapshotting` | | a snapshot is being taken |
| `applying` | | the change is being made |
| `verifying` | | the change was accepted; health is watched for `health_minutes` |
| `restoring` | | it got worse; the previous image is being put back |
| `succeeded` | yes | done and healthy |
| `restored` | yes | put back and healthy; stops updates until `resume` |
| `proposed` | yes | a change request was opened where the item is declared |
| `failed` | yes | nothing changed; or, for a machine's packages, it went wrong and cannot be put back, which stops updates until `resume` |
| `skipped` | yes | not started: the lab, the item, a snapshot or a rule |
| `broken` | yes | the previous image could not be put back healthy; stops updates |

"Rolled out" is what `kubectl rollout status` waits for: the new definition
observed, every wanted instance updated, no instance of the old version
left, and every wanted one available (a StatefulSet also waits for its
revisions to match); ready instances of the old version count for nothing.
"Worse" is: an instance of the new version cannot start (an image pull
error, a crash loop, the rollout gave up), after `health_minutes` it has not
rolled out with at least as many instances available as before, or, once it
did, it stops being so or a container of the new version restarts within
`settle_seconds`.

Putting back writes what the item ran: its reference, or, for a tag that
was not pinned, the tag at the digest it ran (`Run::restore`). The version
put back, and the one a person returned from, is added to the item's
skipped versions. Putting back and the reading a restart needs are tried
again, waiting longer each time, until the run's deadline. Returning to the
previous version (`updates_restore`) is not held by the lab's health, the
item's or a missing snapshot.

Every update of a night or a window is decided again, with a person's
choices as they are then, just before it starts. References are compared by
what they name, so `nginx:1.25` in the cluster is
`docker.io/library/nginx:1.25` in the inventory.

At start, the server finishes or undoes every run it finds unfinished,
asking the cluster what the item runs now:

| Found in | Runs the target | Runs what it ran before | Runs something else |
|---|---|---|---|
| `planned`, `checked`, `snapshotting` | put back | failed | put back |
| `applying`, `verifying` | verify again | failed | put back |
| `restoring` | put back | put back | put back |

### Packages of a machine

A machine whose administrator ran `paapeos-agent install --security-updates`
there ([the agent](agent.md#security-updates),
[ADR 56](../adr/0056-machine-packages.md)) is updated by the same runs, at the
same night or window, once `[updates] apply` is on. Any other machine is shown
for a person (`no_updater`). The run goes from `security updates waiting`, or
`package lists more than a day old` when an advisory names a fix that the old
lists do not show, to `no security updates waiting`.

| Step | What happens |
|---|---|
| `applying` | the machine is drained, unless an operator already had; its attempts have an hour to end, or the run ends `failed` with nothing changed and the next items go on; then its agent is asked |
| `verifying` | the machine's helper ends well, the machine is online, it reported its packages afterwards and no security update is pending; all of it within an hour and `health_minutes`, and still so after `settle_seconds` |
| `succeeded` | the detail says when the machine needs a restart: paapeOS does not restart it |
| `failed` | the detail says why. **Nothing is put back**: a package manager cannot. Updates stop until `resume`, and an alert goes out |

The drain is lifted when the run ends, however it ended, if the run set it.
`updates_restore` is refused for a machine. A server that starts again finds
its run in the state store and goes on with it: the machine is not asked
twice.

One run goes on at a time and is verified before the next begins, so two
control planes are never changed together. A Kubernetes node is drained in
paapeOS's pool only, **not in the cluster**, and a package may restart the
container engine or kubelet: its pods are not moved first.

The lab is unhealthy, and nothing starts, while a `critical` alert fires,
or another workload of the item's namespace has not rolled out, or the item
itself is not healthy.

## Audit

| Action | When |
|---|---|
| `updates.scan`, `updates.apply`, `updates.restore`, `updates.postpone`, `updates.skip`, `updates.pin`, `updates.auto`, `updates.schedule`, `updates.resume` | an operator's action: refused once, else `requested` then its result |
| `updates.run.<state>` | every step of a run; the actor is the person who asked, or `updates` for the window and the nights |

## Configuration

`[updates]` and its tables are in
[configuration](configuration.md#updates). All times are UTC.

## API

| Route | |
|---|---|
| `GET /api/v1/updates` | `Overview`: `enabled`, `apply`, `stopped`, `window` and `night` (start, end), `scan` (`at`, `items`, `sources`), `running` |
| `GET /api/v1/updates/ui` | the same as a screen |
| `GET /api/v1/updates/runs?item=&limit=` | runs, newest first |
| `POST /api/v1/ui/open` with `{"kind": "updates_item", "item": "..."}` | one item as a screen |
| `POST /api/v1/actions/updates_*` | the actions: `updates_scan`, `updates_apply`, `updates_postpone`, `updates_skip`, `updates_pin`, `updates_restore`, `updates_auto`, `updates_schedule`, `updates_resume` |

MCP: the read tool `updates` and one tool per action. Command line:
[`paapeos updates`](cli.md).

## Messages

Through `[comms]`, to the users of `[updates] notify`: one `digest` after
each monthly window (updated, proposed, undone, not started, and what waits
for a person), and an `alert` once per item and advisory for a known
exploited vulnerability that will not be fixed alone, and when a run is
undone or broken, or fails where nothing can be put back.
