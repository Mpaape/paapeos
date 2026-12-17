# 20. The binaries install themselves as services

Date: 2026-12-17. Status: proposed

## Context

paapeOS is a layer over whatever system a machine runs. Until now, running
the server or the agent at boot meant following a recipe per system: a
systemd unit copied by hand, a launchd property list typed from a README, a
Windows Task Scheduler task or a third-party service wrapper, a user made
with one tool or another. Each recipe was a chance to get a permission
wrong (the agent's credential readable by others, a configuration in a
directory anyone can write), and Windows had no real service at all.

The install runs as root or administrator, on systems we do not control:
Linux of any distribution and init system, macOS, Windows. Whatever it
does must be predictable, shown before it happens, and undone if it fails
halfway.

## Decision

`paapeos-agent install` and `paaped install` (and `uninstall`) put the
running binary in place as a service of the system, through a new library,
`paapeos-service`, in two halves:

- **A pure plan.** From a description of the service (its name, the units
  of `deploy/`, its configuration, the arguments it runs with) and facts
  read from the system (which service manager runs, which account tool
  exists, what is already installed, the owners of the directories on the
  way) it computes typed steps. It does no I/O, so it is tested for Linux,
  macOS and Windows on any system, and `--dry-run` prints it.
- **An executor** that runs the steps, records how to undo each, and on a
  failure undoes what the run did, newest first, then says what it could
  not undo. Files are written beside their place with `O_EXCL` and renamed
  over it, the old one kept until the plan succeeds.

What differs per system is an adapter of the plan: systemd when
`/run/systemd/system` exists, `OpenRC` when it runs, launchd on macOS, the
service control manager on Windows. With none of them it refuses and says
what to run by hand, changing nothing; it never guesses. A unit that a
package of the system installed is never installed twice.

Each service runs as its own account with no login and no password: a
system user (`useradd`, `adduser` or BusyBox's), a dynamic user under
systemd for the server, a hidden role account on macOS (`dscl`), and the
virtual account `NT SERVICE\<name>` on Windows, whose data directory's
access list holds only it, SYSTEM and the administrators. The agent joins
as that account; the enrolment token reaches it only through the
environment.

The Windows service is written without `unsafe`: the entry point the
service control manager calls is a plain function that ignores its raw
arguments, instead of the `windows-service` macro that reads them in an
`unsafe` block. The program reads its own command line.

## Consequences

- One command per machine, the same on every system; an upgrade is the
  same command again. The recipes in the guides shrink to that command.
- The unit texts stay single-sourced in `deploy/`: the Debian package and
  the installer use the same files.
- A system with another service manager (runit, s6, a BSD) gets a clear
  refusal and the line to run, not a service. Adding one is an adapter of
  the plan and its tests.
- `--purge` deletes only that service's configuration, data and account;
  the server's state is never deleted without it.
- The plan cannot see everything: a step can still fail on a system that
  behaves differently from its facts; then the run is undone, and what was
  left is said.

## Alternatives

- **Shell scripts per system.** Against the first premise (Rust, always),
  and untestable from one machine.
- **A third-party service wrapper on Windows** (NSSM, WinSW). Another
  program to trust and ship, and it would stop the agent without its grace
  period.
- **A generic service-management crate** (such as `service-manager`). It
  registers and starts services, which is the small part; the accounts,
  the permissions and access lists, the dry run, the undo and the refusals
  are the bulk of the work and would still be ours, so the plan keeps them
  in one tested place.
