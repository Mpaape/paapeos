# Running the machine agent as a service

`paapeos-agent` joins a machine to a paapeOS pool and runs the tasks the
scheduler places on it (see [its README](../../crates/paapeos-agent/README.md)).
It only ever connects out to the server, so the machine needs no open port.

The agent installs itself, as root or administrator:

```sh
export PAAPEOS_ENROLMENT_TOKEN='paapeos_enrol_...'   # from `paapeos pool enroll`
sudo --preserve-env=PAAPEOS_ENROLMENT_TOKEN ./paapeos-agent install --url https://paapeos.example.org
```

It creates the account it runs as (no login, no password), its directory
(readable only by that account), joins as that account and starts the
service; `--dry-run` prints the plan. See
[enrol a machine](../../docs/how-to/enroll-a-machine.md) for the details
per system and [the reference](../../docs/reference/agent.md#install) for
every option. The files here are what it installs, one copy each (the
Debian package uses the systemd unit too):

| File | System | Installed as |
|---|---|---|
| [`paapeos-agent.service`](paapeos-agent.service) | Linux with systemd | `/etc/systemd/system/paapeos-agent.service` |
| [`paapeos-agent-upgrade.path`](paapeos-agent-upgrade.path), [`paapeos-agent-upgrade.service`](paapeos-agent-upgrade.service) | Linux with systemd, only with `install --upgrades` ([how it upgrades itself](../../docs/reference/agent.md#upgrades)) | the same names in `/etc/systemd/system/` |
| [`paapeos-agent-updates.path`](paapeos-agent-updates.path), [`paapeos-agent-updates.service`](paapeos-agent-updates.service) | Linux with systemd, only with `install --security-updates` ([how it installs them](../../docs/reference/agent.md#security-updates)) | the same names in `/etc/systemd/system/` |
| [`paapeos-agent.openrc`](paapeos-agent.openrc) | Linux with OpenRC | `/etc/init.d/paapeos-agent` |
| [`paapeos-agent.plist`](paapeos-agent.plist) | macOS (launchd) | `/Library/LaunchDaemons/paapeos-agent.plist` |

On Windows the agent is a service itself (`paapeos-agent service`, which
only the service control manager runs), registered under the virtual
account `NT SERVICE\paapeos-agent`, with its directory in
`C:\ProgramData\paapeos-agent` limited to that account, SYSTEM and the
administrators.

Whatever the system:

- It runs as **a dedicated unprivileged account**: tasks run as that
  account and can read what it can, including the machine's credential.
- Stopping it (SIGTERM on Unix, a stop from the service control manager on
  Windows) gives what runs its grace period (`--grace-seconds`, 10), reports
  it, and exits; the service manager allows it a minute.
- Exit code `3` means the server refused the machine's credential (it was
  removed, or joined again elsewhere): restarting does not help, a new
  enrolment does. systemd and Windows do not restart it then; OpenRC and
  launchd cannot skip one exit code, so they keep trying until the machine
  joins again or the agent is uninstalled.

## By hand

Where the installer refuses (a Linux with neither systemd nor OpenRC), or
to see what it does: create a system account `paapeos-agent` with no login
and the directory `/var/lib/paapeos-agent` owned by it with mode `0700`;
put the binary at `/usr/local/bin/paapeos-agent`; join once as that
account:

```sh
sudo -u paapeos-agent env PAAPEOS_ENROLMENT_TOKEN=... \
  /usr/local/bin/paapeos-agent --dir /var/lib/paapeos-agent join --url https://paapeos.example.org
```

then have the system start
`/usr/local/bin/paapeos-agent --dir /var/lib/paapeos-agent run` at boot as
that account, and stop it with SIGTERM. With systemd, `KillMode=mixed` in
the unit sends SIGTERM to the agent alone, and whatever a task left behind
is killed with the unit, so nothing outlives the agent.

For containers through rootless Podman, the account needs subordinate ids
(`/etc/subuid`, `/etc/subgid`) and a writable home; through Docker it needs
the `docker` group, which is equivalent to root. Without either, the
machine offers only the process runner.

## Windows limits

The agent holds each task in a job object and stops it by terminating the
job, with everything the task started; there is no grace period for the
task itself. When the agent ends, also by a crash, its tasks end too. The
service's log is `agent.log` in its directory, from the last start. A
crash restarts it after five seconds; an exit with an error code does not.
