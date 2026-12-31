# The `paapeos-agent` command

`paapeos-agent` makes a machine part of the pool: it announces what the
machine is and how busy it is, takes the attempts the scheduler places on
it, runs them, sends their output and reports how they ended. One binary,
for Linux, macOS and Windows on any architecture Rust builds for, and for
phones with [Android](#android). It only
ever connects out to the server, so the machine needs no open port. How to
put it on a machine: [enrol a machine](../how-to/enroll-a-machine.md). The
protocol it speaks: [machine pool API](pool-api.md#machines-the-agents-protocol)
and [ADR 10](../adr/0010-agent-protocol.md).

```text
paapeos-agent [--dir DIR] <command>
```

| Option | Variable | Meaning |
|---|---|---|
| `--dir` | `PAAPEOS_AGENT_DIR` | The agent's directory: its state (the machine's credential), scratch directories, secrets and bundles. The system's per-user data directory when not given (see [Files](#files)). |

## Commands

### `join`

Describes the machine, trades a single-use enrolment token for the
machine's own credential, and keeps it in `state.toml`. Joining again from
the same directory keeps the machine's identity and sends the credential
it holds (only to the server that gave it) as the proof that it is that
machine, so the server enrols it again instead of adding a twin. From
anywhere else, a machine already in the pool needs a token made for it
(`paapeos pool enroll --machine <id>`): knowing its identity is not
enough.

| Option | Variable | Default | Meaning |
|---|---|---|---|
| `--url` | | required | The server's address, such as `https://paapeos.example.org`. |
| `--token` | `PAAPEOS_ENROLMENT_TOKEN` | required | The enrolment token an operator created (`paapeos pool enroll`). Prefer the variable: it stays out of the shell's history and the process list. |
| `--name` | | from the host name | The machine's name in the pool: letters, digits, `-`, `_`, `.`, at most 63. |
| `--label KEY=VALUE` | | none | A label the machine announces, repeatable. Every key goes under `self.` (`zone=attic` is `self.zone`), and a policy never trusts it; only an operator gives the labels a profile may require. A tool is announced the same way: `tool.cargo=1.100` is `self.tool.cargo`. |
| `--max-tasks` | | one per processor | The most attempts it runs at once (1 to 1024). |
| `--storage-group` | | none | The group of machines whose scratch space is the same storage, so its free space is counted once. |
| `--phone` | | no; yes on Android | The machine is a phone: `[pool.power]` rules it, and only tasks of a profile whose `phones` allows it run there. It is kept in the state file. |
| `--virtual-machines` | | `auto` | `auto` offers the `vm` runner where QEMU answers and the machine has room; `none` never does. A server of 0.14.0 or older does not know that runner and refuses a machine that offers it: join it with `none`. It is kept in the state file (`virtual_machines = false`). |
| `--ca` | | none | A certificate authority (PEM file) to trust for the server, besides the usual ones. It is kept in the state file. |
| `--identity` | | the system's | The machine's physical identity, any text (hashed), for systems whose own id is not unique, such as cloned virtual machines. |
| `--gpu SPEC` | | none | A GPU the agent cannot detect (on Windows and macOS, or not NVIDIA's on Linux), repeatable: `id=0,name=TEXT,vendor=TEXT,memory=24GiB`; only `id` is required. It is kept in the state file and replaces a detected GPU of the same id. |

The machine lends the pool all its processors, memory and the disk that
holds its directory; `--max-tasks` caps how many attempts run at once.

### `run`

Opens a session (a new incarnation) and works until it is stopped: sends a
heartbeat with a sample of its load every `heartbeat_seconds` (the server
decides, 10 by default), asks for work by long poll, runs what it gets,
sends its output and reports it. Only one `run` works from a directory at
a time.

Heartbeats send the latest available load sample while the next sample is
measured independently. After a partition, the first successful heartbeat
wakes the work poll and pending reports, so a retry backoff does not delay
them after the connection returns.

When the server keeps package reports (`[updates]` is on), a heartbeat also
carries the system's packages and pending updates: the first time, when the
package database changes, and once a day, never on every beat; after an hour
when the package manager did not say what waits, as while it is busy. See
[updates](updates.md).

When the server measures its network (`[network] measure`, on by default), a
heartbeat also says where the machine stands on it, by its default route, and
whom it has met, from the system's own table of neighbours. When the server gives
it a turn, it times small echoes to the devices the server names, only those on
its own network, under 100 packets a second, and asks them once in a while to
announce their names. It needs no privilege: on Linux the group of its account
inside `net.ipv4.ping_group_range`, on Windows nothing. Linux and Windows measure;
other systems say nothing. See
[let the network measure itself](../how-to/measure-the-network.md).

A sample of a machine with a battery says its charge, whether it is on
external power, the battery's temperature and whether the system slows the
processors down for heat. Linux reads them from
`/sys/class/power_supply` and `/sys/class/thermal`, leaving out the
batteries of mice and other devices; the temperature is the battery's own,
or that of a thermal zone named after it. On Android they come from
Termux:API ([below](#android)). Windows and macOS report nothing.
A reading without a temperature, or one that fails, carries the last
temperature read for three samples, so that a hot machine that misses a
reading is not taken for a cool one.
What the server does with it is in `[pool.power]` of the
[configuration](configuration.md#poolpower).

`join --phone` (and `install --phone`, or `phone = true` in `state.toml`)
says the machine is a phone: `[pool.power]` rules it, and only tasks of a
profile whose `phones` allows it run there.

| Option | Default | Meaning |
|---|---|---|
| `--grace-seconds` | `10` | How long an attempt asked to stop (cancelled, or the agent stopping) has before it is killed. |
| `--container-engine` | `auto` | `auto` (Podman if it answers, else Docker), `podman`, `docker` or `none`. |
| `--virtual-machines` | as `join` was told | `auto` offers the `vm` runner where QEMU answers and the machine has room; `none` never does. |
| `--bundles` | `bundles` in its directory | Where input bundles are looked up, as `sha256-<digest>.tar`, before the server is asked for them. |
| `--log-buffer-bytes` | `4194304` | The most output of one attempt kept while the server cannot be reached; the oldest is dropped first, and the output says how much. |

### `status`

Shows the server and machine it joined, its labels, whether the server
answers, and, when `run` works from the same directory, its incarnation,
last heartbeat, last error, runners and the attempts it holds. `--json`
prints the same as JSON.

### `leave`

Deletes the credential. With `--operator-token` (or `PAAPEOS_TOKEN`, an
operator's API token) it first removes the machine on the server; otherwise
an operator does (`paapeos pool remove`). It refuses while `run` works from
the same directory.

### `facts`

Prints what this machine would announce, as JSON: processors, memory, disk,
GPUs, system, runners and the limits each enforces. It sends nothing.

### `install`

Installs this agent as a service of the system it runs on, joins the pool
and starts it, as root or administrator ([how to](../how-to/enroll-a-machine.md#3-install-it-as-a-service-join-and-start-it),
[ADR 20](../adr/0020-binaries-install-themselves-as-services.md)). It
prints its plan, then each step as it runs; if a step fails it undoes
what this run did and says what it could not undo. Running it again
upgrades the agent and restarts it.

| Option | Variable | Meaning |
|---|---|---|
| `--url` | | The server's address. Needed to join; an agent that joined needs neither it nor a token to upgrade. It may say the address it joined again; another one, without a token, is refused. |
| `--token` | `PAAPEOS_ENROLMENT_TOKEN` | The enrolment token. Prefer the variable. It is handed to the join through its environment only: never an argument, a unit or a file, and never printed. Given again on an agent that joined, it joins again. |
| `--name`, `--label`, `--max-tasks`, `--storage-group`, `--ca`, `--identity`, `--gpu`, `--phone`, `--virtual-machines` | | As for `join`, and read only when joining: on an agent that joined, without a token, `install` refuses them. Change them in `state.toml` and run `install` again without them, or join again; another identity takes joining again, as the server refuses a credential that comes with one it does not know. `--ca` must be readable by the agent's account. |
| `--upgrades` | | How far the agent may upgrade itself when the server asks for it: `off`, `patch` (newer patches of the minor version it runs), `minor` (anything newer of its major version) or `any`. `off` on a first install; when not given, the choice stays as it was. Linux with systemd only ([Upgrades](#upgrades)). |
| `--upgrades-from` | | With `--upgrades`: where upgrades are downloaded from, one directory per version (`URL/v1.2.3/`), such as a mirror for machines without internet access. It must serve the project's own signed files. The project's releases when not given. |
| `--security-updates` | | Let the server ask for this system's security updates, which a helper of root installs: `on` (also with no value) or `off`. Off on a first install; when not given, the choice stays as it was. Linux with systemd only ([Security updates](#security-updates)). |
| `--dry-run` | | Print the plan and change nothing (also without root). |

What it does, per system (`--dir` is not used: the directory is the
system's; on Android it is another matter, [below](#android)):

| System | Service | Account | Directory | Binary |
|---|---|---|---|---|
| Linux, systemd (`/run/systemd/system` exists) | `/etc/systemd/system/paapeos-agent.service` | `paapeos-agent` | `/var/lib/paapeos-agent` | `/usr/local/bin/paapeos-agent` |
| Linux, OpenRC (it runs) | `/etc/init.d/paapeos-agent` | `paapeos-agent` | `/var/lib/paapeos-agent` | `/usr/local/bin/paapeos-agent` |
| macOS | `/Library/LaunchDaemons/paapeos-agent.plist` | `_paapeos-agent`, hidden, id from 200 | `/Library/Application Support/paapeos-agent` | `/usr/local/bin/paapeos-agent` |
| Windows | the service `paapeos-agent`, automatic | `NT SERVICE\paapeos-agent` (virtual) | `C:\ProgramData\paapeos-agent` | `C:\Program Files\paapeOS\paapeos-agent.exe` |

The account has no login and no password; on Linux it is made with
`useradd`, or `adduser` (BusyBox's or the Debian script) where that is all
there is, on macOS with `dscl`. The directory has mode `0700` and belongs
to the account; on Windows its access list holds only the account, SYSTEM
and the administrators, and what is made in it inherits that. A Windows
upgrade first gives the data directory to the Administrators group and
resets its access list, then narrows it again. The
binary is written beside its place and renamed over it. The units are those of
[`deploy/agent`](../../deploy/agent/README.md).

It refuses, before changing anything (exit code 4), when it does not run as
root or administrator; on Linux with neither systemd nor OpenRC (it says
what to start at boot by hand); when a package of the system already
installs `paapeos-agent.service`; when the machine has joined and an option
that only a join reads is given without a token (it names the option and the
state file); when a directory it would write in can be
written by a user other than root (or the one who ran `sudo`); on a fresh
Windows install when the data directory already exists (remove it
deliberately rather than adopting its unknown owner and files); and when the
machine has not joined and no `--url` and token are given. `--upgrades` and
`--security-updates`, other than `off`, are also refused with OpenRC, launchd
and the Windows service control manager, on Android, and for an agent a
package installed.

### `uninstall`

Stops and removes the service, the units of its helpers and its binary, as
root or administrator.
The directory (with the machine's credential) and the account stay, for a
later `install`; `--purge` deletes them too, only those of this agent, after
printing the plan. The machine stays in the pool until an operator removes
it (`paapeos pool remove`). `--dry-run` prints the plan. On Android see
[below](#android). On Windows a
binary that is the program running `uninstall` cannot be deleted; it says
so.

### `service`

Hidden: what the Windows service control manager runs. A stop request
gives what runs its grace period, as SIGTERM does on Unix. The log is
`agent.log` in its directory, from the last start.

### `upgrade`

Hidden: what `paapeos-agent-upgrade.service` runs, as root, when the agent
asked for an upgrade. `--within off|patch|minor|any` is the limit and
`--from URL` the mirror; `install` writes both into the unit.

### `apply-security-updates`

Hidden: what `paapeos-agent-updates.service` runs, as root, when the agent
asked for the system's security updates. It takes no option and no input.

### `man`

`paapeos-agent man <dir>` writes the agent's manual pages into a directory.

## Upgrades

The server may ask the agents to run a newer version
([`[pool.upgrade]`](configuration.md#poolupgrade)). A machine does it only if
its owner said so on the machine, and no further than that
([ADR 53](../adr/0053-agent-upgrades.md)):

```sh
sudo paapeos-agent install --upgrades patch
```

This works on Linux with systemd. Elsewhere `--upgrades` is refused, and an
agent is upgraded by running `install` with the new program. An agent
installed by a Debian or RPM package is upgraded with the package.

1. The agent takes no more work, lets what runs end, and writes the version
   into `upgrade.request`. If the server stops naming it meanwhile, the agent
   goes back to work.
2. `paapeos-agent-upgrade.path` sees the file and starts
   `paapeos-agent-upgrade.service` as root. It refuses a version that is not
   newer, is a pre-release or is beyond the limit; downloads `SHA256SUMS` and
   its signature, which must be this project's release workflow for that
   version; and compares the archive with its sum. Downloads that take more
   than eight minutes in all are given up.
3. It runs the new program's `install`, and waits five minutes for the server
   to answer the new agent. If that does not happen, the version before is
   installed again.

An agent that was refused or put back returns to work and does not ask for
the same version again for twelve hours.

| To | Run |
|---|---|
| see what the last upgrade did, or which check failed | `journalctl -u paapeos-agent-upgrade` |
| see the limit | `systemctl cat paapeos-agent-upgrade.service` |
| turn it off | `sudo paapeos-agent install --upgrades off` |
| watch again after more than ten requests in an hour | `sudo systemctl reset-failed 'paapeos-agent-upgrade.*' && sudo systemctl restart paapeos-agent-upgrade.path` |

A mirror over HTTPS needs a certificate of a public authority; one with a
private authority can serve plain HTTP, since the signature is what counts.

## Security updates

An update run of the server ([updates](updates.md#packages-of-a-machine)) may
ask a machine to install the security updates its package manager has waiting.
A machine does it only if its administrator said so there
([ADR 56](../adr/0056-machine-packages.md)):

```sh
sudo paapeos-agent install --security-updates
```

This works on Linux with systemd, with `apt-get` (Debian, Ubuntu) or `apk`.
Elsewhere the option is refused, and the machine goes on reporting what waits.

1. The server drains the machine, waits for its work to end, and names a run
   in the answer to a heartbeat. The agent makes the empty file
   `updates.request`, once per run.
2. `paapeos-agent-updates.path` sees the file and starts
   `paapeos-agent-updates.service` as root. It deletes the file without
   reading it.
3. With `apt-get` it refreshes the lists, asks `apt-get -s dist-upgrade` what
   would change, and installs the packages that come from a security archive,
   each at that version. It removes no package and keeps the configuration
   files you changed. With `apk`, which marks no update as a security one, it
   runs `apk update` and `apk upgrade`.
4. It writes how it ended to `/var/lib/paapeos-agent-updates/result.json`. The
   agent reads that, reads the packages again and tells the server both.

**It never restarts the machine.** When the system asks for a restart, the run
and the item's page say so. A package may restart services, among them the
container engine or kubelet, and a service that is not restarted keeps the old
library until it is.

To keep a package as it is, use `apt-mark hold`. The settings of
`unattended-upgrades` do not apply here.

| To | Run |
|---|---|
| see what the last run installed, or why it failed | `journalctl -u paapeos-agent-updates` |
| see whether it is allowed | `systemctl status paapeos-agent-updates.path` |
| turn it off | `sudo paapeos-agent install --security-updates off` |
| watch again after more than ten requests in an hour | `sudo systemctl reset-failed 'paapeos-agent-updates.*' && sudo systemctl restart paapeos-agent-updates.path` |

A task runs under the agent's account, so it can make the request too. The
worst result is that the security updates get installed sooner.

## Exit codes

| Code | Meaning |
|---|---|
| `0` | It stopped as asked. |
| `1` | An error; the message says which. For `install` and `uninstall`: a step failed; what that run did was undone, and the message says what was left. |
| `3` | The server refuses the machine's credential: it was removed, or joined again from elsewhere. Restarting does not help; a new enrolment does. A service manager should not restart it on this code. |
| `4` | `install`, `uninstall`, `upgrade` or `apply-security-updates` refused before changing anything (see [`install`](#install)). |
| `130` | A second signal stopped it at once. |

## Files

The directory is `--dir`, else:

| System | Default |
|---|---|
| Linux, Android and other Unix | `$XDG_DATA_HOME/paapeos-agent`, or `~/.local/share/paapeos-agent` |
| macOS | `~/Library/Application Support/paapeos-agent` |
| Windows | `%LOCALAPPDATA%\paapeos-agent` |

| Path | What |
|---|---|
| `state.toml` | The server, the machine's id and name, its identity and **its credential**. Written atomically, mode `0600` in a directory of mode `0700` on Unix; the agent refuses a state file others can read. On Windows it relies on the per-user directory's permissions. |
| `status.json` | What `run` is doing, for `status`. |
| `agent.log` | The log of an agent that Windows' service manager or the script of Termux:Boot started, from its last start. |
| `run.lock` | Held while `run` works. |
| `upgrade.request` | The version the agent asks root's helper for; the helper deletes it at once. |
| `upgrade.asked` | The version it last asked for. |
| `updates.request` | An empty file: the agent asks root's helper for the security updates; the helper deletes it at once. |
| `updates.asked` | The run of security updates it last asked for. |
| `work/` | One scratch directory per attempt, removed when it ends, and all of them when `run` starts. |
| `secrets/` | One file per secret a task may name: `secrets/<name>`, its value with a trailing line break dropped. On Unix a file others can read is refused. |
| `bundles/` | Input bundles put there by hand, `sha256-<64 hex>.tar`; what the agent downloads is not kept. |
| `images/` | Images of virtual machines, `sha256-<64 hex>.qcow2`, put there by hand or downloaded from the server; they stay for the next task. Delete one to free its room. |

## What a task gets

The agent runs an attempt only after the server accepted its start, in a
scratch directory of its own, after checking its inputs.

**Environment.** A minimal one, never the agent's own: `PATH`, `HOME`,
`USER`, `LOGNAME`, `LANG`, `LC_ALL`, `TZ` (and on Windows `SystemRoot`,
`SystemDrive`, `windir`, `ComSpec`, `PATHEXT`, `USERPROFILE`, `USERNAME`,
`APPDATA`, `LOCALAPPDATA`, `ProgramData`, `ProgramFiles`,
`ProgramFiles(x86)`, `NUMBER_OF_PROCESSORS`, `PROCESSOR_ARCHITECTURE`) when
the agent has them (on Android also `PREFIX`, `LD_PRELOAD`,
`ANDROID_ROOT` and `ANDROID_DATA`); then the task's variables and secrets; then the
agent's, which a task cannot override:

| Variable | Value |
|---|---|
| `PAAPEOS_TASK` | the task's id |
| `PAAPEOS_ATTEMPT` | the attempt's generation (1, 2, ...) |
| `PAAPEOS_SCRATCH` | the scratch directory (`/work` in a container or a virtual machine) |
| `TMPDIR`, `TEMP`, `TMP` | the scratch directory |
| `PAAPEOS_GPUS` | the GPU devices it holds, by id |
| `CUDA_VISIBLE_DEVICES`, `NVIDIA_VISIBLE_DEVICES` | the same devices, so it sees only those |

**Inputs.** A bundle is looked up in the bundle directory by its SHA-256
(a shared mount, say); one that is not there is downloaded from the server
with the machine's credential, within ten minutes and only while the
attempt's lease holds. Either way it is hashed, and unpacked only if it
matches; otherwise the attempt is refused (`input_mismatch`) before
anything runs, and the task fails. A bundle the server does not have or
does not send (a server older than the route answers 404, or it went away
during the download) refuses the attempt as `input_unavailable`, and the
task goes back to the queue, where that machine is left out for ten
minutes unless its agent starts again. A git input is fetched with the
machine's `git` (`https`, `http`, `ssh` or `git`), checked out at its full
commit id, and the checkout is verified. An input's path, like a process's
working directory, must stay inside the scratch directory: one that goes
through a symbolic link (which an earlier input may have made) is refused
(`unsupported`), and a bundle is copied and checked beside the scratch
directory, not in it.

**Secrets.** A task names a secret; its value never travels. The agent
reads it from `secrets/<name>` and puts it in the task's environment.

**Redaction.** Secret values, values marked sensitive and the machine's
credential are replaced by `[redacted]` in the output the agent sends, even
across two writes. It is best effort: a value shorter than four bytes, or
one the task encodes or transforms, gets through.

## Runners

| Runner | Offered when | Enforces | Notes |
|---|---|---|---|
| `process` | always | time | The program runs directly, never through a shell. On Unix it leads its own process group, and stopping it stops every process in it. On Windows it and everything it starts are held in a job object, and stopping it terminates the job, also the processes whose parent already exited; there is no grace period for the task. The job ends with the agent: if the agent crashes or is ended, its tasks end with it. |
| `container` | `podman` or `docker` is on the `PATH`, answers, and runs Linux containers; never on Android | processor, memory, time, network | It announces the system and architecture its containers run on, as the engine's `info` says (`linux/arm64` on a Mac with Apple silicon, for instance), and the scheduler compares a task's `--os` and `--arch` with those, not with the machine's; an engine whose `info` does not say is taken to run the machine's own. An engine set to Windows containers is not offered. The scratch directory is mounted at `/work`; `--cpus` and `--memory` from the task's requirements; `--network none` when it must have no network; the GPUs it holds. Variables reach it through an environment file only the agent's user can read, beside the scratch directory and removed with the attempt: never through the engine command's own environment (which runs on the machine, outside the container) nor its command line. A value with a line break is refused. Disk is not limited. |
| `vm` | `qemu-system-x86_64` or `qemu-system-aarch64` (the machine's own architecture) is on the `PATH` and answers, and the machine has at least 512 MiB of memory; on Linux and macOS, never on Android | processor, memory, disk, time, network | [Below](#virtual-machines). |

A task whose isolation is `required` is refused (`limit_unavailable`) on a
runner that cannot enforce every limit it asks for, and the scheduler does
not place it there in the first place. The `cluster` runner is the
server's own ([Kubernetes nodes as machines](../how-to/use-kubernetes-nodes-as-machines.md)),
never an agent's.

### Virtual machines

Each attempt starts a QEMU virtual machine of its own and throws it away
([ADR 58](../adr/0058-virtual-machine-runner.md)). It was tried on Linux with
Alpine 3.23 (`x86_64` and `aarch64`) and Debian 13 (`x86_64`).

- **The image** is a qcow2 file with cloud-init and its NoCloud source, as the
  cloud images of the usual distributions are, and with `sh`, `tar` and
  `mkfs.ext4`. The task names it by its digest. The agent looks for
  `images/sha256-<64 hex>.qcow2`, then in the bundle directory, then asks the
  server, and hashes it before every start. An image that names another file
  is refused (`unsupported`). It is never written.
- **How it starts.** On `x86_64`, with a BIOS: an image that only starts with
  UEFI does not run. On `aarch64`, with the UEFI firmware that comes with QEMU
  or in the package `qemu-efi-aarch64` or `edk2-aarch64`; without one the
  runner is not offered.
- **Speed.** Where the agent's account may open `/dev/kvm`, a guest runs at
  the processor's own speed; elsewhere it is emulated, about ten times slower,
  and the agent's log says so when it starts. For an agent installed as a
  service, add the group: `sudo usermod -aG kvm paapeos-agent`, then restart
  it.
- **The program** runs as the guest's administrator, in `/work`, which holds
  the inputs. Its standard output and standard error arrive together.
- **Limits.** `cpu_millis` is rounded up to whole processors. `memory_bytes`
  is the guest's whole memory, system included, at least 256 MiB; QEMU itself
  uses some more. `disk_bytes` is the size of `/work`; a task that asks for
  none gets 1 GiB, or twice its inputs when that is more. What the guest
  writes to its own system goes to a temporary file, at most as large as the
  image says its disk is. The time counts from the start of the machine. A
  task with no network gets no network card; some images (Debian's) then wait
  two minutes for one before they go on.
- **The network**, when the task may use it, is reached as the agent's account
  would reach it, services that listen only on the machine included.
- **When it is stopped**, the machine is turned off at once, with no grace.
- **When the guest does not do its part** (it never begins the task, or stops
  before the task ends), the attempt fails and the end of the guest's console
  is added to its output.
- The files of `artifacts` are taken out after a success: regular files only.
  They need room for an archive of them, at most twice the size of `/work`.

## GPUs

Detected without a vendor library: NVIDIA GPUs on Linux, from the driver's
files (`/proc/driver/nvidia/gpus/*/information`), each by its UUID.
Nothing else is detected: on Windows and macOS, and for GPUs of other
vendors, declare them on `join` with `--gpu`
(`id=0,name=TEXT,vendor=TEXT,memory=24GiB`, repeatable; only `id` is
required). The id is what a task holding the GPU finds in `PAAPEOS_GPUS`
(and, for NVIDIA's, in `CUDA_VISIBLE_DEVICES`), so give the one its tools
expect, such as the device's index. A machine with no GPU, detected or
declared, takes no task that asks for one.

## Android

The agent for Android (`aarch64-linux-android`, Android 7 or later) runs in
the terminal app Termux, without root, and runs plain programs only
([ADR 51](../adr/0051-phones-as-machines.md)). Take Termux and its add-ons
Termux:Boot and Termux:API from one source, F-Droid or their GitHub
releases: add-ons from another one do not work with it. The whole way, from
a QR code, is [use a phone as a machine](../how-to/use-a-phone-as-a-machine.md);
the install script of a server puts the agent in `$PREFIX/bin` first.

`install` needs no root there. It joins as `join` does, from the directory
of `--dir` or the default one, and writes `~/.termux/boot/paapeos-agent`,
which Termux:Boot runs when the phone starts (open that app once after
installing it). The script takes a wake lock and runs the agent, from where
its file is, in the foreground. `install` starts nothing itself: it prints
the command that does. Outside a Termux session it refuses (exit code 4).
`uninstall` removes the script; `--purge` also deletes what the agent keeps
in its directory, and refuses while the agent runs. The agent's own file
stays.

What differs from Linux, because Android hides it from an app:

| What | On Android |
|---|---|
| System | `android`, never `linux`: a task that asks for `linux` does not go there. The machine is always a phone, so a task goes there only when its profile's `phones` allows it, also when it names no system. |
| Name | From the phone's model: every Android calls itself `localhost`. |
| Identity | Android shows apps no id of its installation. One is made on the first `join` and kept in `state.toml`; joining again keeps it. When Termux's data is deleted the phone joins as another machine: remove the old one. |
| Processors | Those the agent may use, when the list is hidden. |
| Free processor time | When the machine's load is hidden, every processor less what the agent's own tasks use. What other apps use is **not** counted. |
| Battery | From `termux-battery-status` (`pkg install termux-api`, and the app Termux:API), asked with every sample for at most 5 seconds. Without it the phone reports no power, and `[pool.power]` gives it no task (`power_unknown`). It does not say whether heat slows the processors down. |
| Containers, GPUs | Not looked for. |

Android 12 and later may end the processes an app started (its "phantom
process" limit), and many makers' battery savers end apps in the background,
**despite the wake lock**. Exempt Termux from battery optimisation. An
attempt ended with its agent is lost like that of any machine that goes away
([leases](#leases-signals-and-stopping)). An agent that was ended starts
again with the phone, or by hand.

## Leases, signals and stopping

- Every heartbeat renews the leases of the attempts the agent holds,
  counted from when the heartbeat was **sent**. When a lease runs out (the
  server cannot be reached, or does not renew it), the agent kills the
  attempt's whole process tree and reports it `fenced`, never succeeded.
  A lease runs out on whichever clock says so first: the monotonic clock,
  which a change of the system's time does not move, or the wall clock,
  which goes on while the machine sleeps (the monotonic clock stops then
  on Linux and macOS). A laptop that wakes after a lease kills the attempt
  within a second, before its next heartbeat.
- A `conflict` answer to a start or a report (others changed the same
  records first) is asked again, like a server that cannot be reached.
- A heartbeat's answer may fence an attempt (killed, nothing reported) or
  cancel it (asked to stop, killed after the grace period, reported
  `cancelled`).
- A report is sent again, with a growing pause (1 to 30 seconds), until the
  server takes it or refuses it; an attempt the server refuses
  (`not_current`) is forgotten.
- On Ctrl-C or SIGTERM (on Windows also Ctrl-Break, the console closing and
  the system shutting down) it stops asking for work, asks what runs to
  stop, kills what is left after the grace period, reports it `fenced`, and
  exits. A second signal exits at once (code 130).

## Platforms

| System | Built and tested by | Notes |
|---|---|---|
| Linux (`x86_64`, `aarch64`) | CI on every push; the end-to-end tests of `crates/paaped/tests` run a real agent | rootless Podman preferred for containers |
| macOS (`x86_64`, `aarch64`) | CI builds and runs the agent's tests | no GPU detection; launchd notes in [deploy/agent](../../deploy/agent/README.md) |
| Windows (`x86_64`) | CI builds and runs the agent's tests | a job object holds each task: see the `process` runner; Task Scheduler notes in [deploy/agent](../../deploy/agent/README.md) |
| Android 7 and later (`aarch64`) | CI builds it, and `x86_64` too, and runs none of it: no telephone has tried it yet | in Termux; see [Android](#android) |
| FreeBSD and others | not built by CI | builds from source where its dependencies do |
