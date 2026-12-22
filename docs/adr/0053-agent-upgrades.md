# 53. An agent upgrades itself through a small root helper

Date: 2026-12-22. Status: proposed. Amends [ADR 10](0010-agent-protocol.md)
and [ADR 43](0043-installers.md).

## Context

The server names, in the answer to a heartbeat, the version it wants a
machine to run (`[pool.upgrade]`, ADR 43). The agent cannot act on it: it
runs under an account without privileges, and its program and unit belong to
root. That has to stay so. Tasks run under the agent's own account, so
whatever the agent may do, a task may do.

The name in a heartbeat is a request, not proof. The server may be
compromised, and so may a task.

## Decision

**The agent only asks.** When a heartbeat names a version within the owner's
limit, the agent stops asking for work, waits until it holds no attempt, and
writes `upgrade.request` in its directory: the version and nothing else. It
resumes work when the server stops naming the version, or when the upgrade
did not replace it within ten minutes, and does not ask for the same version
again for twelve hours.

**A root helper does the upgrade.** `paapeos-agent upgrade` runs once per
request, started by a systemd path unit that watches for the file. It:

1. reads the request as untrusted input (no link followed, only a regular
   file, at most 128 bytes, a version and nothing else) and deletes it;
2. refuses a version that is not newer than the installed one, is a
   pre-release, or is beyond the limit;
3. downloads `SHA256SUMS` and its Sigstore bundle, and verifies them with
   `paapeos-provenance` for this project's release workflow and that tag;
4. downloads the archive for this machine and compares its SHA-256, and gives
   up after eight minutes in all: the agent takes work again after ten, and an
   upgrade that came later would cut it;
5. unpacks the one program in a directory only root can enter, and keeps a
   copy of the installed one beside it;
6. runs the new program's `install`, whose plan replaces the service and
   undoes a run that fails (ADR 20);
7. waits up to five minutes for the new agent to have a heartbeat answered.
   If that does not happen, the old program's `install` puts it back.

**The owner opts in on the machine.** `paapeos-agent install --upgrades
off|patch|minor|any`, `off` by default. The limit is an argument in the
helper's unit, which only root can write: neither the server nor the agent
can widen it. `install` without the option leaves the choice as it was.
`--upgrades-from` names a mirror of the release files, also kept in the unit.
A mirror is a place, never a signer: nothing in the program chooses another
trust root.

**Linux with systemd only, for now.** With launchd, the Windows service
control manager and OpenRC, `--upgrades` refuses and says so. An agent
installed by a Debian or RPM package refuses too: the package's repository
upgrades it, and two owners of one program would undo each other.

### What an attacker can do

| Who | Can | Cannot |
|---|---|---|
| A compromised server, or a task under the agent's account | choose among releases signed by this project, newer than the installed one and within the limit; make the machine restart its agent; hold an upgrade back; write a false `status.json`, so that a new agent that does not work is kept | install anything unsigned, go back to an older version, widen the limit, choose where root writes, pass root an argument other than a version |
| Whoever controls the mirror or the network | withhold a release | change one: the signature and the sums are checked on the machine |
| Whoever controls the project's release workflow | everything, as with any install | |

The helper is a new privilege boundary: a program that runs as root because
an unprivileged account asked. Everything it reads from that account is the
request and, to decide whether to go back, two fields of `status.json`, both
read without following links and up to a fixed size. It writes nothing in
the agent's directory; it only deletes the request.

## Consequences

- A pool stays current without a visit to each machine. On the machines that
  opt in, one more thing runs as root; on the others, nothing changes.
- An upgrade waits for the work in progress, however long; the server asks
  again on another night.
- A server that is down while an agent restarts makes that upgrade go back.
  It is asked again later.
- Going back installs the previous program with its own `install`: a release
  that changed the format of `state.toml` would have to keep it readable by
  the version before.
- The path unit stops after ten requests in an hour, which a task can cause.
  `systemctl reset-failed` and a restart of the path unit start it again.
- A change of Sigstore's trust root needs a release installed by hand on
  machines whose agent is older than the change.

## Alternatives

- **Let the agent write its own program.** A task could then replace the
  agent for good, and the limit would be the agent's word.
- **The server sends the program.** The signature would still have to be
  checked by root on the machine, and the server would carry the traffic.
- **self-replace 1.5.1, self_update 1.4.0.** The first swaps a running
  program, the second downloads a release and does the same. Neither knows
  the service, its unit and account, going back when the service does not
  come up, or this signature.
- **A timer that asks for the newest release.** It would ignore the night
  hours, the number of machines at once and the version the operator chose.
- **A long-lived root service with a socket.** More code running as root,
  all the time, for something that happens a few times a year.
