# Updates

What paapeOS knows about what is installed, what is newer and what is
vulnerable, and how it applies updates. The design is
[ADR 34](../adr/0034-updates.md); setting it up is
[Keep the lab patched](../how-to/keep-the-lab-patched.md).
Apps and programs get their newer versions from an index, one JSON file:
[the update index](update-index.md) ([ADR 59](../adr/0059-updates-of-apps-and-programs.md));
using one is [Install apps from an index](../how-to/install-apps-from-an-index.md).

## Items

An item is one thing that can be updated, written
`kind:source/scope/name[/part]`:

| Kind | Example | What | From |
|---|---|---|---|
| `image` | `image:cluster/web/site/app` | the image of one container of a workload | each `[[services]]` of adapter `kubernetes`: Deployments, StatefulSets and DaemonSets, with the digest their pods run |
| `image` | `image:nas/shop/web` | the image of one service of a Compose project | each `[[services]]` of adapter `docker`: the containers with Compose's labels, running or not, but those of `compose run`; the digest is the one their image has in its registry (`RepoDigests`) |
| `packages` | `packages:pool/machines/nas` | the system packages of one machine of the pool | the machine's agent, read from `os-release` and the dpkg or apk database when the agent starts, and again with the pending updates when the database changes and once a day |
| `paapeos` | `paapeos:paapeos/server/paaped` | this server | the server's own version; newer ones from `[updates] self_image`, or, without it, from the entry `server` of the project's index. Nothing here applies them |
| `app` | `app:apps/paapeos/bookmarks` | one installed app; the middle part is the id of the index it came from, or `hand` | the apps an operator installed, while `[app_platform]` is on |
| `program` | `program:programs/paapeos/android` | one program the server keeps for the network's devices, and the index it came from | the programs an operator asked the server to keep |

Traits an adapter tells: `stateful` (a StatefulSet, or a workload with any
volume but `configMap`, `secret`, `projected`, `downwardAPI` and
`emptyDir`; a Compose service with a volume or a directory of the machine
it may write to), `database` (the image's repository is a well-known
database's), `exposed` (not told by any adapter yet: unknown counts as
exposed), `in_a_file` (a Compose service: its image is written in a file that
has to change with it) and `caution`: `runs_paapeos` (the workload paapeOS
runs in, by its own pod or container, or `[updates] self_image`: only a
person updates it, and never the container this server runs in) or
`ordered_start` (a StatefulSet whose `podManagementPolicy` is not
`Parallel`: never updated by paapeOS).

Items of one product are shown as one row and counted once: a Helm release
or chart, else a common label of the workload (`app.kubernetes.io/part-of`,
`app.kubernetes.io/instance`, `app.kubernetes.io/name`, `k8s-app`, `app`),
else the namespace and registry owner; an item alone is a product of its
own. Tapping a product shows its pieces, where the technical item references
are.

The agent asks the package manager what it would update, without root and
changing nothing: `apt-get -s dist-upgrade` on Debian and Ubuntu, where an
update from a security archive counts as a security one, and `apk version` on
Alpine, which marks none, so advisories decide there. The answer is only as
new as the package lists, which `apt-get update` or `apk update` refreshes
with root: the agent's report says when that was (`lists_refreshed_at`, `0`
when there are none), and the machine's page says so when they are more than a
day old. An agent that starts tells what is installed before it asks, so what
waits is then what was last known, or unknown when the packages changed. The
agent does not refresh the lists; an update of the machine does
([below](#packages-of-a-machine)).
`can_apply` in the report says whether the machine's administrator lets paapeOS
install them. When the package manager fails or has no lists, the item says that newer
versions could not be looked for, and what waits is unknown.

An `app` or a `program` gets newer versions only from the index it came
from, by id **and** address. One installed by hand is never offered any, even
when an index has an entry with its key; when the index of that id is read
from another address, the item says so and is offered nothing. An app that its audience or a rule of
[`[access]`](configuration.md) keeps from somebody is no item to them, nor
are its runs, and nobody updates one they are not granted to operate.

A machine's package report is kept under a key of its own in the state
store, written only when it changed and only while `[updates]` is on; it is
never part of the machine's record or of `GET /api/v1/pool/machines`.

## Programs kept for devices

An operator chooses a program of an index (`updates_keep`), and the server
keeps it for the network's devices
([how to](../how-to/offer-programs-to-devices.md)). There is one per key,
from one index; to take it from another, forget it first. An entry of kind
`app`, the server itself, and one whose range leaves this server out are
refused.

- **Where**: the record is in the state store, the files in
  `<[state] path>.programs/<key>/<version>/`. Without `[state] path`, keeping
  is refused. The version offered and the one before are kept.
- **A version** is offered only once every file is there with the size and
  the SHA-256 the index lists; the record is written last. After a failure
  the old version is still the one offered. At start, before unfinished runs
  are looked at, the server removes unfinished downloads and what no record
  names.
- **Names**: each file keeps the last name of its address, which must be a
  plain name, and no other file's in the entry.
- **Update and restore** are runs of its item. A version still on the disk is
  offered again without a download; any other must be the one its own index,
  at the same address, lists now.
- **Health**: ready when the files are there with their sizes. When they are
  gone, `updates_keep` downloads the version its index lists now.
- **Who reads**: any signed-in device, members included. Operators keep and
  forget.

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
runs. Every update is written as an exact tag and digest. Two image
references are the same when their tags are equal and one digest begins the
other with at least eight hexadecimal characters (a shortened digest is the
same digest): such an item is up to date, not an update.

An app or a program is offered its index's entry when that is a higher
version ([SemVer](https://semver.org) order), whatever its size; of the
tracks only `none` counts, and offers nothing. What is applied is written
`<key>:<version>@sha256:<digest>`, the digest being the one of
[the entry's files](update-index.md).

## Looking at the indexes

An index is looked at only when `[updates.sources] index` (the project's) or
`[[updates.indexes]]` names it, or an operator [added it](#apps-from-an-index).
Of two with the same id the configuration's counts. A scan looks at each one whose last look is
`[updates] index_hours` old (12), and `updates_scan`, asked by a person, at
all of them at once. A look that fails counts as one: it is not tried again
before its time, and the last good read stays. So does it when the index says
it is another one, lowers a version or changes the files of one; the reason
names the entry. Each index is a source of the scan, `index:<id>`. Why it
could not be read may name an address inside the network, so only operators
see it. Neither is anybody else told where an index other than the project's
is read from: its address, and those of its files, are empty for them, here
and in what `GET /api/v1/apps/installed` says of an app's `origin`, and why an
update failed is told to them without the addresses in it, in the runs and in
[the audit log](api.md#get-apiv1auditlimit100). A page about a version on the
host of such an index is not told to them either, here and in the programs the
server keeps (`GET /api/v1/updates/programs`); a device that updates itself
needs none. Operators see them without their query, where a key may be.

The project's own index was read as a server reads it, from the release
v0.14.0, and believed by the signature of that release
([`updates/index`](https://github.com/Mpaape/paapeos/blob/main/.github/live/updates/index.sh)).

## Apps from an index

| Action | Does | Refused when |
|---|---|---|
| `updates_index_add` (`address`) | reads the index now and, when it can, keeps its id and address and looks at it from then on | it cannot be read or does not check; its id is `paapeos` or `hand`; an index with its id is here already, at this address or another; 32 were added already |
| `updates_index_remove` (`index`) | forgets an index an operator added; what came from it stays, and is offered nothing | the configuration names it, or nobody added it |
| `updates_install` (`index`, `key`, `endpoint`, `service`) | installs an app the last look found, granting it nothing | see below |

All three are an operator's and audited; the last two ask first. Installing
needs `[app_platform] enabled`, and updating what was installed also
`[updates] apply`.

A manifest is used, to install or to update, only when all of this holds; the
refusal says which did not:

1. the entry is an `app` whose range includes this server's version;
2. its bytes have the size and the SHA-256 the index gives (both sums are in
   the reason);
3. it is a valid [manifest](app-manifest.md) whose `app.id` is the entry's
   `key` and whose `app.version` is the entry's `version`;
4. everything an app installed or updated by hand has to pass: its section,
   the service it talks to, an `endpoint` in `[app_platform] allowed_hosts`
   that answers as that app, a version that does not go back.

An update also needs the index to offer still the version the run is for, at
the address the app came from; otherwise it asks to look again. It keeps the
grants the new manifest still asks for, and the app's `origin` gets the
digest of the new entry. A failed one ends `failed` and changes nothing.

An app is not put back to an earlier version: `updates_restore` is refused
for one. Every manifest it had is kept with it
(`GET /api/v1/apps/installed/{id}`), for a person to remove the app and
install one by hand. Updating by hand an app that came from an index leaves
it following that index.

## Coverage

What `coverage` says about an item's vulnerabilities:

| State | Means |
|---|---|
| `checked` | what is read of it was checked: a machine's system packages (`scope: os_packages`), or an image's system packages and Python, Node and Rust libraries (`scope: os_packages_and_libraries`). Go, Java and other libraries are not read |
| `not_checked` | the source that would check it is off |
| `unsupported` | nothing this build reads can tell: no package database and no library it reads (a static image), a system OSV does not cover with no library beside it, or a digest it does not know |
| `too_large` | the image is above `[updates.limits]` |
| `failed` | checking failed, with the reason |
| `partial` | checked, but not all of it, with the reason: the source had more than one scan reads (more than ten pages of one package, or 2000 advisories), a file of the image was too large to read, its system's packages could not be read or are not covered. What is listed is true, and there may be more |

Only `checked` with no advisory means "none known". An item whose flaws were
not checked shows "not checked" on its page and in the command line, never
"0 vulnerabilities". What an image holds
is kept by digest (`updates.contents/v2/<digest>` in the state store) and read
once; it is forgotten when no item runs or could become that digest.

### What is read of an image

With `[updates.sources] image_contents`, the layers of the image are read,
in order and with their whiteouts:

| What | Read from | Asked of OSV as |
|---|---|---|
| system packages | `etc/os-release`, `var/lib/dpkg/status`, `var/lib/dpkg/status.d/*`, `lib/apk/db/installed` | the distribution |
| Python libraries | each `*.dist-info/METADATA` that no package of the system owns | `PyPI` |
| Node libraries | the `package.json` of each package under `node_modules` with a name and a version, that no package of the system owns; not the application's own | `npm` |
| Rust crates | executables built with [`cargo auditable`](https://github.com/rust-secure-code/cargo-auditable): the crates of crates.io inside them | `crates.io` |

A distribution repairs a library of its own packages without changing its
version, so its own advisories answer for it and `PyPI`'s or `npm`'s would name
what is already repaired. Owned means:

- on Debian and Ubuntu, a Python library in `usr/lib/python3/dist-packages`;
- on Alpine, a file that `lib/apk/db/installed` lists and that still has the
  checksum written there: one that `pip` or `npm` replaced since counts as the
  application's;
- on Rocky Linux, AlmaLinux and others with `rpm`, a Python library whose
  `INSTALLER` says `rpm`. A Node library that `rpm` installed cannot be told
  from another without `rpm`'s database, which is not read, and is compared
  with `npm`'s advisories: when one is listed, look for its CVE in the
  distribution's own advisories, and skip the update when it is repaired there.

Go, Java and other libraries, a Python package installed without
`dist-info`, and a Rust program built without `cargo auditable` are not
seen. A `METADATA` or `package.json` over 4 MiB, an executable over 256 MiB,
a list of crates over 8 MiB, more than 100 000 libraries in the files of one
image or more than 20 000 packages in all are left out, and the coverage is
`partial` and says so.

Tried on hosted runners against real images, which `updates/contents` of the
[live workflow](https://github.com/Mpaape/paapeos/blob/main/.github/live/updates/contents.sh)
builds and pushes to a registry: Alpine 3.23.4 with its own `py3-pip`,
`py3-urllib3` and `npm`, and Rocky Linux 9.7 with its own `python3-pip`. Of
what `pip` and `npm` added, and of a program built with `cargo auditable`
0.7.8, each library was read with its version; none of the systems' own was.

Systems OSV is asked about: Debian, Ubuntu, Alpine, Rocky Linux and
AlmaLinux, by `os-release` `ID` and `VERSION_ID`.

## Decisions

| `when` | `why` |
|---|---|
| `tonight` (the next quiet night) | `exploited` (known exploited, CISA KEV), `critical_exposed` (critical, exposed or exposure unknown), `likely_exploited` (high, EPSS ≥ 0.5) |
| `window` (the next monthly window) | `routine`, or `managed` (proposed in git then) |
| `manual` (a person) | `major`, `database`, `floating`, `no_snapshot`, `auto_off`, `no_updater`, `file_elsewhere` (a Compose service whose files `[[updates.compose]]` does not list: a project on another host, for one), `runs_paapeos`, `ordered_start` |
| `held` | `server_too_old` (it needs a newer paapeOS than this server), `server_too_new` (it works only with an older one), `pinned`, `skipped`, `postponed` |
| `up_to_date` | `up_to_date` |

An `app` or a `program` waits for a person (`auto_off`) unless a rule or a
person says `auto`. One that does not work with this server's version is held
back, whatever anybody chose: a person who asks for it is refused, and what
is installed stays as it is. The screen lists those apart.

Read in this order: whether it works with this server, a person's choices, then what is never automatic,
then risk. `urgent` is set whenever an advisory the update fixes is urgent,
even when the update waits for a person.

## Runs

A run updates one item, journaled in the state store before each step.

| State | Ended | Means |
|---|---|---|
| `planned` | | written, nothing done |
| `checked` | | the lab and the item were healthy |
| `snapshotting` | | a [snapshot](#snapshots-before-an-update) is being taken |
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

An app or a program goes through the same journal, the same checks and the
same recovery. It does not settle: the run ends at the first healthy read
after the change. An unhealthy lab holds it as it holds an image.

At start, the server finishes or undoes every run it finds unfinished,
asking the cluster what the item runs now:

| Found in | Runs the target | Runs what it ran before | Runs something else |
|---|---|---|---|
| `planned`, `checked`, `snapshotting` | put back | failed | put back |
| `applying`, `verifying` | verify again | failed | put back |
| `restoring` | put back | put back | put back |

### Snapshots before an update

An update of a `stateful` image of a namespace listed in
[`[[updates.clusters]]`](configuration.md#updatesclusters) starts, unless
`snapshots = false`, by taking one `snapshot.storage.k8s.io/v1`
`VolumeSnapshot` of every claim of the workload: those its pods mount and,
for a StatefulSet, `<template>-<workload>-<n>` of each template and instance.
The image changes only once every one says `readyToUse`, within
`health_minutes`. The run keeps their names (`snapshot`).

A run ends `failed`, with nothing changed and the snapshots it had asked for
deleted, and the reason says which of these it was:

- a volume that holds data is not a claim (`hostPath`, `nfs` and the like),
  and is named; or there is no claim at all;
- the cluster has no `VolumeSnapshot` API (the CRDs and the snapshot
  controller are not installed);
- a snapshot did not become ready: the claim is named, with what the cluster
  says. Many storage classes of a home lab take no snapshots, such as
  `local-path`, `hostPath` and plain NFS;
- the updater's account may not create them (the manifest's rules are
  missing).

A rule with `without_snapshot = true` lets the update go on without one, and
the run's detail says why none was taken. A StatefulSet whose instances start
one after the other is never updated, with snapshots or not: what gains them
are Deployments with claims and StatefulSets with `podManagementPolicy:
Parallel`.

The snapshots of the last three updates of an item are kept; older ones that
paapeOS made (label and annotation `paapeos.io/item`) are deleted. No other
snapshot is touched.

**A failed update puts the image back, not the data.** Restoring a snapshot
is [a person's act](../how-to/keep-the-lab-patched.md#restore-the-data-from-a-snapshot).

### Services of a Compose project

A project listed in [`[[updates.compose]]`](configuration.md#updatescompose)
is updated in its own files, by the same runs. Any other is shown, and is
updated by hand or [through git](../how-to/keep-the-lab-patched.md#5-workloads-declared-in-git).

| Step | What happens |
|---|---|
| read | `docker compose config` says what the files mean, and the hash it gives the service must be the one its containers were made with |
| edit | the exact text of the image is replaced in the one place that has it, and the file is written whole, with its owner and permissions. `docker.io/` stays left out where it was |
| check | `docker compose config` again: only the image of that service may have changed, or the file is put back |
| up | `docker compose up --detach --no-deps <service>`; if it fails, the file is put back |
| health | every container of the service runs and its health check, when it has one, passes. One that exits with an error, or is still restarting after three restarts, has failed |

Refused, with nothing changed, when:

- the text is in no listed file, in more than one place (a comment counts),
  or comes from a variable;
- the image is built from the project's files (`build`);
- the files do not say what runs: they were edited since, the project was
  brought up with others too, or this server sees them at another path or
  with other variables;
- it is the container paapeOS runs in: the command would end with it,
  halfway. A person is refused too;
- the service is a job that ended: it is not healthy.

A project is brought up with as many containers of the service as its files
say. Putting back is the same change with the previous image: the text the
file had, or, for a tag that was not pinned, that tag at the digest it ran.
A server that stopped between the edit and the `up` finds the file and the
containers apart, and puts the file back. Nothing snapshots a volume of
Compose, so a service that keeps data waits for a person unless its rule
says `without_snapshot = true`. The lab's health is the one of the
project's other containers.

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
| `verifying` | the machine's helper ends well, the machine is online, it reported its packages afterwards and no security update is pending (a package manager that cannot say what waits is a run that went wrong); all of it within an hour and `health_minutes`, and still so after `settle_seconds` |
| `succeeded` | the detail says when the machine needs a restart: paapeOS does not restart it |
| `failed` | the detail says why. **Nothing is put back**: a package manager cannot. Updates stop until `resume`, and an alert goes out |

The drain is lifted when the run ends, however it ended, if the run set it; one
that could not be lifted then is lifted when the next run of the machine starts.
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
| `updates.scan`, `updates.apply`, `updates.restore`, `updates.postpone`, `updates.skip`, `updates.pin`, `updates.auto`, `updates.schedule`, `updates.resume`, `updates.index.add`, `updates.index.remove`, `updates.install`, `updates.keep`, `updates.forget` | an operator's action: refused once, else `requested` then its result |
| `app.install`, `app.update` | the app itself, when it comes from an index: by the operator who installs it, and by `updates` for a run |
| `updates.run.<state>` | every step of a run; the actor is the person who asked, or `updates` for the window and the nights |

## Configuration

`[updates]` and its tables are in
[configuration](configuration.md#updates). All times are UTC.

## API

| Route | |
|---|---|
| `GET /api/v1/updates` | `Overview`: `enabled`, `apply`, `stopped`, `window` and `night` (start, end), `scan` (`at`, `items`, `sources`), `running`, `indexes` (each index looked at: `id`, `name`, `address`, `trust`, `looked_at`, `error`, `added`, and its `entries`, each with `fit` and the `item` and version `installed` from it) |
| `GET /api/v1/updates/ui` | the same as a screen |
| `GET /api/v1/updates/runs?item=&limit=` | runs, newest first |
| `GET /api/v1/updates/programs` | `Offers`: `programs`, each an `Offer`: `key`, `name`, `index`, `version`, `page` and `files` (`platform`, `name`, `url` on this server, `size`, `sha256`); none while updates are off |
| `GET /api/v1/updates/programs/{key}` | one `Offer`; `404` when it is not kept |
| `GET /api/v1/updates/programs/{key}/files/{platform}` | the file, as a download; `404` when the program is not kept or has no such platform, `503` when it is not whole on the disk |
| `POST /api/v1/ui/open` with `{"kind": "updates_item", "item": "..."}` | one item as a screen |
| `POST /api/v1/actions/updates_*` | the actions: `updates_scan`, `updates_apply`, `updates_postpone`, `updates_skip`, `updates_pin`, `updates_restore`, `updates_auto`, `updates_schedule`, `updates_resume`, `updates_index_add`, `updates_index_remove`, `updates_install`, `updates_keep`, `updates_forget` |

MCP: the read tool `updates` and one tool per action. Command line:
[`paapeos updates`](cli.md).

## Messages

Through `[comms]`, to the users of `[updates] notify`: one `digest` after
each monthly window (updated, proposed, undone, not started, and what waits
for a person), and an `alert` once per item and advisory for a known
exploited vulnerability that will not be fixed alone, and when a run is
undone or broken, or fails where nothing can be put back. A newer version of an app or a program is one `notice` per
item and version, which says why when it is held back; a skipped version is
not told, and the next one is.
