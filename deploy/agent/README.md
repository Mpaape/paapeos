# Running the machine agent as a service

`paapeos-agent` joins a machine to a paapeOS pool and runs the tasks the
scheduler places on it (see [its README](../../crates/paapeos-agent/README.md)).
It only ever connects out to the server, so the machine needs no open port.

Whatever the system:

- Run it as **a dedicated unprivileged user**: tasks run as that user and can
  read what it can, including the machine's credential.
- Join once, as that user, with a single-use enrolment token an operator
  created (`POST /api/v1/pool/enrolments`), then start `paapeos-agent run`
  at boot.
- Stopping it nicely (SIGTERM on Unix, Ctrl-C or Ctrl-Break on Windows) gives
  what runs its grace period (`--grace-seconds`, 10 by default), reports it,
  and exits. Allow the service manager a stop timeout longer than that.
- Exit code `3` means the server refused the machine's credential (it was
  removed, or joined again elsewhere): restarting does not help, a new
  enrolment does.

## Linux (systemd)

[`paapeos-agent.service`](paapeos-agent.service) runs the agent as the user
`paapeos-agent` with its directory in `/var/lib/paapeos-agent`; the steps
are at the top of the file. With `KillMode=mixed`, SIGTERM reaches the
agent alone, and whatever a task left behind is killed with the unit, so
nothing outlives the agent.

For containers through rootless Podman, the user needs subordinate ids
(`/etc/subuid`, `/etc/subgid`) and a writable home; through Docker it needs
the `docker` group, which is equivalent to root. Without either, the
machine offers only the process runner.

## macOS (launchd)

The agent's directory defaults to
`~/Library/Application Support/paapeos-agent` of the user that runs it. A
daemon that runs at boot as a dedicated user, in
`/Library/LaunchDaemons/paapeos-agent.plist` (owned by `root:wheel`, mode
`0644`):

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>paapeos-agent</string>
  <key>UserName</key>
  <string>paapeos-agent</string>
  <key>ProgramArguments</key>
  <array>
    <string>/usr/local/bin/paapeos-agent</string>
    <string>--dir</string>
    <string>/usr/local/var/paapeos-agent</string>
    <string>run</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>ExitTimeOut</key>
  <integer>60</integer>
  <key>StandardErrorPath</key>
  <string>/usr/local/var/log/paapeos-agent.log</string>
</dict>
</plist>
```

Create `/usr/local/var/paapeos-agent` owned by that user with mode `0700`,
join with `--dir /usr/local/var/paapeos-agent`, then
`sudo launchctl bootstrap system /Library/LaunchDaemons/paapeos-agent.plist`.
launchd sends SIGTERM on stop and SIGKILL after `ExitTimeOut`. It cannot
skip restarting on one exit code, so after exit code `3` it keeps trying
(every ten seconds) until the machine joins again or the daemon is removed
(`launchctl bootout system/paapeos-agent`).

## Windows

The agent's directory defaults to `%LOCALAPPDATA%\paapeos-agent` of the
user that runs it, a per-user directory that only that user, the
administrators and the system can read. The agent does not change Windows
permissions itself (it sets `0600`/`0700` on Unix only), so if you pass
`--dir`, choose a directory with the same restriction; `C:\ProgramData`,
for one, is readable by every user unless its permissions are narrowed:

```powershell
icacls C:\ProgramData\paapeos-agent /inheritance:r /grant:r "paapeos-agent:(OI)(CI)F" "SYSTEM:(OI)(CI)F" "Administrators:(OI)(CI)F"
```

The binary is not a Windows service itself. Two ways to start it at boot:

- **Task Scheduler**: a task triggered *At startup*, run as the dedicated
  user *whether the user is logged on or not*, with the action
  `paapeos-agent.exe run` and *If the task is already running: do not start
  a new instance*.
- **A service wrapper** that runs a console program as a service. Prefer
  one that stops it with Ctrl-C or Ctrl-Break: the agent then gives what
  runs its grace period and reports it.

Limits on Windows: the agent stops a task by terminating its process and
every descendant it can find (there is no process group to signal, so no
grace period for the task itself), and a process whose parent already
exited is not found. If the agent itself is terminated without a signal
(Task Scheduler's *End*, for one), the tasks it started keep running until
they end; the server sees their lease run out and marks their attempts
uncertain.
