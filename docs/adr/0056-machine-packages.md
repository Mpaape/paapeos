# 56. A machine's security packages, installed by a small root helper

Date: 2026-12-22. Status: proposed. Amends [ADR 10](0010-agent-protocol.md)
and [ADR 34](0034-updates.md).

## Context

Updates (ADR 34) read which packages each machine of the pool has and which
security updates wait, and stop there: a person logs in to install them. The
agent cannot do it. It runs under an account without privileges, and has to:
tasks run under the same account, so whatever the agent may do, a task may do.

Packages also differ from images in one way that decides the design: there is
no going back. A package manager does not put a system back as it was, and
paapeOS must not say that it can.

## Decision

**A root helper installs, and takes no input.** `paapeos-agent
apply-security-updates` runs once per request, started by a systemd path unit.
The request is an empty file, `updates.request`, in the agent's directory. The
helper deletes it without reading it. It has no arguments, and reads nothing
else that the agent's account, a task or the server can write. It then:

1. refreshes the package lists (`apt-get update`, `apk update`);
2. on Debian and Ubuntu, asks `apt-get -s dist-upgrade` what it would replace,
   keeps the packages that come from a security archive, and installs exactly
   those, each at the version the simulation named, with `--no-remove` and the
   configuration files the administrator changed left as they are. A package
   that was installed automatically stays marked so. On a system of `apk`,
   which marks no update as a security one, it runs `apk upgrade`;
3. writes how it ended to `/var/lib/paapeos-agent-updates/result.json`, a
   directory only root can write.

It never restarts the machine. A restart that is needed is said to a person.

**The machine's administrator opts in on the machine.** `paapeos-agent install
--security-updates` writes the two units; `off` removes them; without the
option the choice stays as it was. It is off by default. The server cannot
turn it on. A machine says in its package report whether it can
(`can_apply`), from its registration on.

**The server asks through the heartbeat.** The answer to a heartbeat names a
run (`maintenance`) until that run has ended. The agent makes the request once
per run, and says in its next heartbeats how the run stands: `waiting`, `done`
or `failed` with the reason. It says that a run ended only together with a
package report read after it. Nothing is sent to a server that did not ask, so
an older one never sees the new field.

**An update run of ADR 34 does the rest**, with an updater for machines:

- it drains the machine, unless an operator already had, waits up to an hour
  for its attempts to end, and only then asks;
- the change is healthy when the helper ended well, the machine is online, it
  reported its packages after the run and nothing security is pending;
- the drain is lifted at the end of the run, however it ended, if the run set
  it;
- there is no restore. An `Updater` says whether it can (`can_restore`), and
  this one cannot: a bad run ends `failed`, says why, stops the updates until
  an operator resumes them, and alerts;
- one run goes on at a time, and it is verified before the next begins, so two
  control planes are never changed together.

What the run asked of the machine is kept in the state store, so a server that
restarts in the middle goes on watching the same run, and never asks twice.

**Linux with systemd only, for now.** With OpenRC, launchd, the Windows service
control manager and on Android `--security-updates` refuses and says so; those
machines still report. An agent installed by a Debian or RPM package has no
such option yet either.

### What an attacker can do

| Who | Can | Cannot |
|---|---|---|
| A task under the agent's account, or a compromised server | make root install the security updates that the machine's own package sources offer, sooner than planned; repeat it up to ten times in an hour, after which the path unit stops; claim to the server that a run ended well or badly | choose a package, a version or a source; pass root a word; restart the machine; make root write where it chooses |
| Whoever controls the machine's package sources | what they could already do: the package manager checks their signatures, and the helper turns no check off | |

The worst result of a forged request is that security updates get installed.
That is why the request carries nothing: with nothing to read, there is nothing
to get wrong.

## Consequences

- A machine that opts in is patched at the quiet night or the monthly window
  without a visit. One more thing runs there as root, on request only.
- **A package may restart services**, the container engine and kubelet among
  them. A Kubernetes node is drained in paapeOS's pool only, not in the
  cluster: its pods are not moved first.
- A service that is not restarted keeps running the old library until it is.
  The machine's own tools decide that (`needrestart`, where installed).
- The helper's unit is not sandboxed as the others are: a package may write
  anywhere in the system, load a module or add an account.
- An administrator keeps a package back with the system's own means (`apt-mark
  hold`), which the simulation respects. The settings of `unattended-upgrades`
  do not apply.
- A failed run may leave packages half configured. The helper does not repair
  that: the reason is shown, and a person looks.

## Alternatives

- **`unattended-upgrade` where it is installed.** Its own configuration says
  what it installs and whether it restarts the machine: Debian's default takes
  every update of a point release besides the security ones, and an
  administrator may have turned `Automatic-Reboot` on. It has no option that
  overrides either. The helper would then not install security updates only,
  nor could it promise not to restart the machine.
- **`sudo` rules for the agent's account.** Tasks would have them too.
- **The server names the packages.** Root would then read names chosen
  elsewhere, for no gain: the machine knows best what waits.
- **A snapshot of the file system before.** Not every machine can make one, and
  putting it back takes a restart. It can come later as a `Snapshots` adapter.
- **A timer on the machine.** That is `unattended-upgrades`, and stays a good
  choice. It does not drain the machine, wait its turn or tell the server.
