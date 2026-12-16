# How to enrol a machine in the pool

Any machine that can reach the server can join the pool and run its tasks:
a Linux server, a Mac, a Windows desktop with a GPU, a single-board
computer. It runs one program, `paapeos-agent`, which only ever connects
out to the server, so the machine needs no open port and may sit behind
NAT. The first time through, follow the
[tutorial](../tutorials/add-a-machine-to-the-pool.md) instead.

## Before you start

- The pool is on (`[pool] enabled = true` with `[auth] mode = "token"`; see
  [configuration](../reference/configuration.md#pool)), and you have an
  operator's token for the `paapeos` command.
- The machine reaches the server's address. Use `https`: over plain `http`
  whoever controls the network can read the machine's credential and send it
  work (the agent warns).

## 1. Create an enrolment token

On any computer with the `paapeos` command, signed in as an operator:

```sh
paapeos pool enroll --note "attic workstation"
```

It prints a token, valid for one hour and for one machine, and the line to
run on the machine:

```text
paapeos-agent join --url https://paapeos.example.org --token paapeos_enrol_... && paapeos-agent run
```

`--ttl 15m` makes it shorter (at least one minute, at most seven days);
`--server http://192.0.2.10:8080` uses another address when the machine
reaches the server at one different from yours. The web interface does the
same on `/pool/enrol`. The token is shown once; treat it like a password
until it is used.

## 2. Install the agent

Each release has the agent ready to run, from 0.10.0 on:
`paapeos-agent-<version>-<target>.tar.gz` for Linux
(`x86_64`/`aarch64-unknown-linux-musl`, static) and macOS
(`x86_64`/`aarch64-apple-darwin`), and
`paapeos-agent-<version>-x86_64-pc-windows-msvc.zip` for Windows. Check it
against `SHA256SUMS` ([verify a release](verify-a-release.md)) and unpack
it. Or build it with Rust (1.90 or newer):

```sh
cargo install --locked --path crates/paapeos-agent   # from a clone of this repository
```

## 3. Join and start it

Run the agent as **a dedicated user without privileges**: tasks run as that
user and can read what it can, including the machine's credential. What
follows creates that user, joins and starts the agent at boot. Each system
keeps the agent's directory, with its credential, readable only by that
user.

### Linux

With [the Debian package](install-on-debian.md#a-machine-of-the-pool) the
user, the directory and the unit are already there: only join and enable it.

```sh
sudo install -m 0755 paapeos-agent /usr/local/bin/
sudo useradd --system --home-dir /var/lib/paapeos-agent --shell /usr/sbin/nologin paapeos-agent
sudo install -d -m 0700 -o paapeos-agent -g paapeos-agent /var/lib/paapeos-agent
sudo -u paapeos-agent env PAAPEOS_AGENT_DIR=/var/lib/paapeos-agent \
  PAAPEOS_ENROLMENT_TOKEN='paapeos_enrol_...' \
  paapeos-agent join --url https://paapeos.example.org --label zone=attic
sudo install -m 0644 deploy/agent/paapeos-agent.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now paapeos-agent
```

The unit, in [`deploy/agent`](../../deploy/agent/README.md), runs the agent
as that user with its directory in `/var/lib/paapeos-agent`, gives a task
its grace period on stop, and does not restart after exit code 3 (the
machine was removed). Its hardening lets tasks write only in that directory
(their scratch directories and the user's home are there) and in their own
`/tmp`; loosen it if they must write elsewhere. For container tasks, install rootless Podman for that
user (it needs entries in `/etc/subuid` and `/etc/subgid`); the `docker`
group would work too, but it is equivalent to root.

### macOS

Create a standard user `paapeos-agent` that nobody signs in as (System
Settings, Users & Groups), then:

```sh
sudo install -m 0755 paapeos-agent /usr/local/bin/
sudo install -d -m 0700 -o paapeos-agent /usr/local/var/paapeos-agent
sudo -u paapeos-agent env PAAPEOS_ENROLMENT_TOKEN='paapeos_enrol_...' \
  paapeos-agent --dir /usr/local/var/paapeos-agent join --url https://paapeos.example.org
```

Then install the launchd daemon of [`deploy/agent`](../../deploy/agent/README.md#macos-launchd)
as `/Library/LaunchDaemons/paapeos-agent.plist` and start it:

```sh
sudo launchctl bootstrap system /Library/LaunchDaemons/paapeos-agent.plist
```

launchd cannot skip restarting on one exit code, so after exit code 3 it keeps
trying until the machine joins again or you remove the daemon
(`sudo launchctl bootout system/paapeos-agent`). GPUs are not detected on
macOS, so the machine takes no task that asks for one.

### Windows

In PowerShell, as an administrator:

```powershell
New-LocalUser -Name paapeos-agent -Password (Read-Host -AsSecureString "Password")
New-Item -ItemType Directory "C:\Program Files\paapeos-agent"
Copy-Item paapeos-agent.exe "C:\Program Files\paapeos-agent\"
New-Item -ItemType Directory C:\ProgramData\paapeos-agent
icacls C:\ProgramData\paapeos-agent /inheritance:r /grant:r "paapeos-agent:(OI)(CI)F" "SYSTEM:(OI)(CI)F" "Administrators:(OI)(CI)F"
```

The `icacls` line matters: `C:\ProgramData` is readable by every user
unless its permissions are narrowed, and the agent does not change Windows
permissions itself. Then, as that user (`runas /user:paapeos-agent
powershell`):

```powershell
$env:PAAPEOS_ENROLMENT_TOKEN = 'paapeos_enrol_...'
& "C:\Program Files\paapeos-agent\paapeos-agent.exe" --dir C:\ProgramData\paapeos-agent join --url https://paapeos.example.org
```

To start it at boot, create a Task Scheduler task triggered *At startup*,
run as that user *whether the user is logged on or not*, with the action
`"C:\Program Files\paapeos-agent\paapeos-agent.exe" --dir C:\ProgramData\paapeos-agent run`
and *If the task is already running: do not start a new instance*. Or use a
service wrapper that stops it with Ctrl-C or Ctrl-Break, so what runs gets
its grace period.

On Windows the agent stops a task by terminating it and every descendant
it finds, with no grace period for the task itself, and GPUs are not
detected. See [deploy/agent](../../deploy/agent/README.md#windows) for the
details.

## 4. Check it

```sh
paapeos pool machines
paapeos pool show 3        # its id, as the list shows it
```

The machine shows `online` once its first heartbeat arrives, with its
architecture, system, processors, memory, GPUs, the runners it offers and
the limits each enforces. On the machine, `paapeos-agent status` says
whether it works and what it holds.

## 5. Give it the labels a profile trusts

What the machine said of itself (`--label zone=attic` is `self.zone`) is
never trusted by a policy. When a profile requires a label (say, only
machines labelled `trust=builds` run builds), an operator gives it:

```sh
paapeos pool label 3 trust=builds
```

## Variations

- **More than one agent per host**, or a test: give each its own `--dir`.
- **Cloned virtual machines** often share the system's id: give each
  `--identity <any unique text>` on `join`, or the second is refused as
  a machine already in the pool.
- **A server with an internal certificate authority**: `join --ca ca.pem`.
- **Machines that share their scratch storage** (an NFS export, say):
  give them the same `--storage-group`, so its free space counts once.
- **Fewer attempts at once**: `join --max-tasks 2`.
- **Join again** with a new token from the same directory: the credential
  it holds proves the machine, which keeps its id and its drain; its
  operator labels must be given again. If the directory, and so the
  credential, was lost, make the token for the machine
  (`paapeos pool enroll --machine <id>`), or remove the machine first: a
  plain token never takes over a machine already in the pool.
- **GPUs the agent cannot detect** (on Windows and macOS, or not NVIDIA's
  on Linux): declare them, `join --gpu id=0,name="Example GPU",vendor=amd,memory=16GiB`.
  Only NVIDIA GPUs on Linux are found by themselves.

## Take a machine out

```sh
paapeos pool drain 3     # finishes what it runs, takes nothing new
paapeos pool remove 3    # revokes its credential
```

Then stop the service and delete its directory, or run
`paapeos-agent leave` there. What a removed machine was running becomes
uncertain and follows its lease; see
[the pool and its scheduler](../explanation/pool-and-scheduler.md#when-things-fail).
