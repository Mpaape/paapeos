# How paapeOS keeps the lab patched

A phone keeps itself up to date without being asked, and it rarely breaks.
It knows exactly what is installed, it asks one trusted place what is newer,
it waits for the night, it checks that it still works after, and it goes
back when it does not. paapeOS does the same for a homelab
([ADR 34](../adr/0034-updates.md)), with three differences: a lab is many
things from many places, the owner wants to know what is vulnerable before
anything changes, and a homelab is often declared in git.

## Three questions, each a port

**What is installed?** An *inventory* answers items: each container image
with the digest its pods run (from Kubernetes), each machine's packages
(from its agent), and paapeOS itself. The core never knows where an item
came from.

**What is newer?** A *registry* answers tags and digests. A tag is read as a
version only when it looks like one, and compared only with tags of the
same shape and variant, so `1.25.3-alpine` never moves to `1.26` or to a
Debian variant. Every update is pinned to a digest: what was checked is what
runs.

**What is vulnerable?** An image's packages are read from its layers (the
same dpkg and apk databases the agent reads on a machine) and sent to OSV,
which gathers the distributions' own security trackers. CISA's catalogue
says what is known to be exploited, EPSS how likely the rest is. An item
that nothing could check says so: "not checked" is never shown as "no
vulnerabilities".

## One decision, pure

The decision is a pure function of the core: an item, what it could become,
the advisories that fixes, its rule and a person's choices. A person's
choices come first (pin, skip, postpone); then what is never automatic
(majors, databases, floating tags, data without a snapshot); then risk:
exploited or critical goes tonight, the rest at the monthly window. Because
it is pure, the screen, the command line and the scheduler all show the same
answer, and it is tested without a network.

## A run that can always be finished

Changing what runs is the most dangerous thing paapeOS does, so a run is a
journal: each step is written before it is taken. The lab must be healthy
before, a stateful item needs a snapshot, health is compared with health
before, and anything worse puts back the exact reference that ran. If the
server dies in the middle, the journal says where, and the cluster says what
runs now: the run is verified again, put back, or ended as never having
happened. It never stays unknown.

## Read first, write second

Turning updates on only reads, and only from the sources you name. Applying
is a second switch, and the cluster credential that can change images is a
separate service account limited to the namespaces you list, so paapeOS
reading the cluster never implies paapeOS changing it. A workload declared
in git gets a pull request instead of a change that the next sync would
undo.

## Little noise

One summary a month, and an immediate message only for an exploited
vulnerability that will not be fixed alone, once per item and advisory. The
same rule holds for paapeOS's own repository: Dependabot groups its updates
monthly, security ones come at once, and a daily cargo-deny run watches the
advisories between two months.
