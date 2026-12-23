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

The same is on the screen: **Updates** is in the navigation of viewers and
operators once `[updates] enabled = true` (a declared section with the id
`updates` takes its place, and Settings, Interface can hide it). An
operator's **Look now** asks the sources at once.

The images come from every `[[services]]` of adapter `kubernetes`, and from
the Compose projects of every one of adapter `docker`. A
machine's packages come from its agent, which reads the databases of dpkg and
apk (Debian, Ubuntu, Alpine and their derivatives) when it starts working,
when they change and once a day.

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

A workload that keeps data is updated only after a snapshot of each of its
volume claims is ready. That needs, in the cluster, the snapshot CRDs, the
snapshot controller and storage whose CSI driver takes snapshots, with a
`VolumeSnapshotClass` (set `snapshot_class` if none is the default). Many
home storage classes take none (`local-path`, `hostPath`, plain NFS): there
the run fails, says why and changes nothing
([details](../reference/updates.md#snapshots-before-an-update)). If you would
rather update such a workload without a snapshot, say so:

```toml
[[updates.rules]]
pattern = "image:cluster/web/site/*"
without_snapshot = true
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

### Docker Compose

A Compose project is updated in the file you wrote: paapeOS replaces the text
of the image, runs `docker compose up` for that service, and puts the old text
back if the new version does not become healthy.

```toml
[[services]]
id = "nas"
adapter = "docker"
url = "http://192.0.2.20:2375"

[[updates.compose]]
service = "nas"
project = "shop"
files = ["/srv/shop/compose.yaml"]        # every file it is brought up with
engine = "unix:///var/run/docker.sock"    # when the address above is read-only
```

What it needs, where `paaped` runs:

- **The `docker` command with its Compose plugin**, 2.30 or later. The container image of
  paapeOS has neither (it holds the server alone, with no shell), so this works
  with `paaped` installed on the machine, or in an image of your own that adds
  them.
- **An engine it may change.** Whoever reaches it controls that machine: give it
  to paapeOS only if you accept that. The read-only proxy of `url` stays as it
  is.
- **The files at the same path** as when you brought the project up, writable,
  with their directory: a file is replaced whole, so mount the directory into a
  container, never the file alone. Its `.env` counts too.

Write each image as plain text (`image: registry.example.org/lab/site:1.0.0`),
once: one that comes from a variable, or whose text is in two places, a comment
included, is refused and nothing changes. So is a project whose files were
edited and not brought up since.

A service that writes to a volume or a directory waits for you, since nothing
here snapshots it; a rule with `without_snapshot = true` lets it go alone. The
file goes back, the data does not. A project on another machine is shown with
"Its file is not one this server may change": update it there, or keep its file
in git ([below](#5-workloads-declared-in-git)).

### Where layers are read

If paapeOS runs in the cluster with `deploy/kubernetes/paapeos.yaml`, its
`/tmp` is a 1 GiB `emptyDir`, where images' layers are read one at a time;
raise its `sizeLimit` if you raise `[updates.limits] layer_mib`.

## Restore the data from a snapshot

When an update goes wrong, paapeOS puts the previous **image** back. It does
not put the **data** back: what the new version wrote or migrated stays. If
the previous version cannot work with it, restore the snapshot yourself. The
steps are for a Deployment `site` in namespace `web`, container `app`, with
the claim `site-data`.

1. Find the snapshot taken before the update. Its name starts with the
   claim's, then the run's (`paapeos updates runs image:cluster/web/site/app`
   lists the runs):

   ```sh
   kubectl -n web get volumesnapshot -l paapeos.io/item=site.app \
     --sort-by=.metadata.creationTimestamp
   ```

2. Stop the workload, and wait for its pods to be gone:

   ```sh
   kubectl -n web scale deployment/site --replicas=0
   ```

3. With it stopped, set the image of before the update, unless paapeOS
   already put it back:

   ```sh
   kubectl -n web set image deployment/site app=registry.example.org/lab/site:1.0.0
   ```

4. Replace the claim by one made from the snapshot. **Deleting the claim
   deletes what is on it now**: take a snapshot or a copy of it first if you
   may want it. Write down its storage class, size and access modes
   (`kubectl -n web get pvc site-data -o yaml`), then:

   ```sh
   kubectl -n web delete pvc site-data
   kubectl apply -f - <<'YAML'
   apiVersion: v1
   kind: PersistentVolumeClaim
   metadata:
     name: site-data
     namespace: web
   spec:
     storageClassName: csi-class
     accessModes: [ReadWriteOnce]
     resources:
       requests:
         storage: 10Gi        # no less than the snapshot's restore size
     dataSource:
       apiGroup: snapshot.storage.k8s.io
       kind: VolumeSnapshot
       name: site-data-run-0000000007-abcde
   YAML
   ```

   Do the same for each claim of the workload. A StatefulSet's claims are
   replaced the same way, keeping their names.

5. Start it again, look at it, and let updates go on:

   ```sh
   kubectl -n web scale deployment/site --replicas=1
   kubectl -n web rollout status deployment/site
   paapeos updates resume
   ```

A snapshot usually lives in the same storage as the volume: it undoes an
update, and is not a backup.

## 3. Let it patch your machines

Each machine of the pool reports the security updates that wait on it. To let
paapeOS install them, say so on the machine, as root (Linux with systemd, with
an agent installed by `paapeos-agent install`):

```sh
sudo paapeos-agent install --security-updates
```

With `apply = true` on the server, the machine is then updated at the quiet
night or the monthly window: it takes no new work, finishes what it runs, has
the security packages installed by a small helper of root, and takes work
again once nothing is pending. To do it now:

```sh
paapeos updates apply packages:pool/machines/nas
```

Know this before you turn it on:

- **It cannot be undone.** A run that goes wrong ends `failed`, tells you, and
  stops every update until `paapeos updates resume`.
- **The machine is never restarted.** When it needs a restart, its page in
  Updates says so.
- A package may restart services, such as the container engine or kubelet. A
  Kubernetes node is not drained in the cluster: run `kubectl drain` yourself
  if its pods must move first.
- To keep a package as it is, run `sudo apt-mark hold <package>` there.

`sudo paapeos-agent install --security-updates off` takes it back
([details](../reference/agent.md#security-updates)).

## 4. Choose, per item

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

## 5. Workloads declared in git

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
the pinned new one, on a branch `paapeos/update-<name>-<version>`. The file of
a Compose project works the same way (`pattern = "image:nas/shop/*"`); whatever
brings the project up from git then applies it.

## What it does not do yet

- Install packages on macOS, Windows or Linux without systemd, or on a machine
  whose agent came from a Debian or RPM package: they are reported and checked,
  and wait for you.
- Restart a machine, or drain a Kubernetes node in its cluster.
- Restore a snapshot by itself, or take one of a volume that is not a claim.
- Update the container paapeOS itself runs in under Docker, or snapshot a volume
  of Compose.
- Read every library inside an image: Python, Node and Rust (built with
  `cargo auditable`) libraries are checked beside the system's packages, but
  not Go modules, Java archives or others. A machine's report has its system
  packages only.
