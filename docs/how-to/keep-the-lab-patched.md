# Keep the lab patched

paapeOS can look for newer versions and known vulnerabilities in what it
manages, fix them at night or once a month, and tell you once a month what
it did ([ADR 34](../adr/0034-updates.md)). It starts read-only, and nothing
leaves the server until you turn on a source.

## 1. See what is old or vulnerable

```toml
[updates]
enabled = true

[updates.sources]
registries = true       # newer tags and digests of your images
image_contents = true   # read the images' layers for packages and libraries
osv = true              # advisories from OSV.dev
kev = true              # CISA's known exploited vulnerabilities
epss = true             # how likely each is to be exploited
```

Check and restart:

```sh
paaped --check
paapeos updates
```

`paapeos updates` says one sentence ("Everything is up to date", "2
updates on 2027-01-03 at 03:00"), then what is available and when, then
everything installed with whether it was checked. **Not checked is not
safe**: an item says "Not checked" when no source looked at it, and "Cannot
be checked" for an image with no package database and no library paapeOS
reads (a static binary).

The images come from every `[[services]]` of adapter `kubernetes`. A
machine's packages come from its agent (Debian, Ubuntu, Alpine, Rocky,
AlmaLinux), read when the agent starts.

A registry that needs credentials, or speaks plain HTTP on your network:

```toml
[[updates.registries]]
host = "registry.example.org"
token_file = "/run/secrets/registry-token"   # user:password, or a token
```

## 2. Let it apply updates

Applying is a second switch, and a cluster needs a credential of its own,
limited to the namespaces you choose.

1. Read `deploy/kubernetes/updates.yaml`, change `web` to your namespaces
   (one Role and RoleBinding each), and apply it.
2. Mount the token of its Secret into paaped's pod, for example at
   `/run/secrets/paapeos-updater/token`.
3. Configure:

```toml
[updates]
enabled = true
apply = true
notify = ["ana"]        # the monthly summary, through [comms]

[[updates.clusters]]
service = "cluster"
namespaces = ["web", "media"]
token_file = "/run/secrets/paapeos-updater/token"
```

From now on:

- what fixes a known exploited vulnerability (or a critical one) is applied
  at the next quiet night, 02:00 to 05:00 UTC;
- everything else waits for the monthly window, the first Sunday at 03:00
  UTC;
- major versions, databases, floating tags (`latest`) and anything that
  keeps data with no way to snapshot it wait for you.

Every update is pinned to an exact tag and digest. It does not start when an
alert is critical or another workload of the namespace is down. It counts as
done once the rollout finished as `kubectl rollout status` would say and
then stayed healthy for two minutes (`settle_seconds`) with no container
restarting; otherwise it is put back, at the exact digest that ran before,
that version is skipped from then on, and nothing else is applied until you
run `paapeos updates resume`. `paapeos updates restore` works even when the
lab is unhealthy: that is when you need it.

Two kinds of workload are never updated alone: the one paapeOS runs in
(a person may still update it), and a StatefulSet whose instances start one
after the other (`podManagementPolicy` other than `Parallel`), which
paapeOS does not update at all, because a broken version would block
putting the previous one back.

If paapeOS runs in the cluster with `deploy/kubernetes/paapeos.yaml`, its
`/tmp` is a 1 GiB `emptyDir`, where images' layers are read one at a time;
raise its `sizeLimit` if you raise `[updates.limits] layer_mib`.

## 3. Choose, per item

```sh
paapeos updates show image:cluster/web/site/app
paapeos updates apply image:cluster/web/site/app
paapeos updates postpone image:cluster/web/site/app --days 14
paapeos updates skip image:cluster/web/site/app
paapeos updates pin image:cluster/web/site/app
paapeos updates auto image:cluster/web/site/app off
paapeos updates restore image:cluster/web/site/app
paapeos updates schedule --week 5 --weekday sat --start 01:00 --hours 2
```

The same buttons are on the updates screen (`/updates`, the terminal
interface's Updates tab, any front end through `/api/v1/updates/ui`).

Rules in the configuration set what a group of items follows:

```toml
[[updates.rules]]
pattern = "image:cluster/media/*"
track = "minor"          # digest, patch (default), minor, major or none

[[updates.rules]]
pattern = "image:cluster/db/*"
auto = false             # only when I say
```

## 4. Workloads declared in git

If a workload's image is declared in a git repository that the cluster
follows, changing it in the cluster would be undone. Tell paapeOS where it
is declared, and it opens a pull request there instead:

```toml
[[services]]
id = "forge"
adapter = "forgejo"
url = "https://git.example.org"
token_file = "/run/secrets/forge-token"   # may push branches and open pull requests

[[updates.managed]]
pattern = "image:cluster/web/*"
forge = "forge"
repository = "lab/infra"
path = "apps/web.yaml"
branch = "main"
```

The pull request replaces the exact image reference the cluster runs with
the pinned new one, on a branch `paapeos/update-<name>-<version>`.

## What it does not do yet

- Apply a machine's packages: they are reported and checked, and wait for
  you.
- Take snapshots: no storage adapter can yet, so a stateful item is refused
  unless a rule says `without_snapshot = true`.
- Read every library inside an image: Python, Node and Rust (built with
  `cargo auditable`) libraries are checked beside the system's packages, but
  not Go modules, Java archives or others. A machine's report has its system
  packages only.
