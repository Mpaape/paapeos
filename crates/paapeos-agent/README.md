# paapeos-agent

The paapeOS machine agent: one small binary that runs on any machine
(Linux, macOS, Windows, any architecture; a phone with Android) and makes
it part of the pool. It announces what the machine is and how loaded it is,
takes the attempts the scheduler places on it, runs them, sends their output
and reports how they ended. The protocol it speaks is fixed in
[ADR 10](../../docs/adr/0010-agent-protocol.md); the pool and the scheduler
are explained in [ADR 9](../../docs/adr/0009-machine-pool-and-scheduler.md).

## Place in the architecture

The agent is a client of the JSON API, like `paapeos-cli`, built on
`paapeos-client` and the contract types of `paapeos-core`
(`paapeos_core::pool`, `paapeos_core::api::pool`):

```text
paapeos-agent ──> paapeos-client ──HTTP──> paapeos-web ──> paapeos-app ──> paapeos-core
             └──> paapeos-core (pool types, contract)
```

It always connects to the server, never the other way round, so a machine
behind NAT or a firewall can join, and it takes work only from the server
it joined, over its own connection.

## Commands

```sh
# An operator creates a single-use enrolment token (POST /api/v1/pool/enrolments).
export PAAPEOS_ENROLMENT_TOKEN=...            # stays out of the shell history
paapeos-agent join --url https://paapeos.example.org --label zone=attic --label tool.cargo=1.100
paapeos-agent run                             # work until Ctrl-C or SIGTERM
paapeos-agent status                          # what it joined and what it does (--json)
paapeos-agent leave                           # forget the credential
paapeos-agent facts                           # what this machine announces, as JSON
```

- **`join`** describes the machine (processors, memory, disk, GPUs, system,
  runners), trades the enrolment token for the machine's own credential and
  keeps it. `--name` (the host name when not given), `--label key=value`
  (repeatable; every key goes under `self.`, which a policy never trusts:
  only an operator's labels are), `--max-tasks`, `--storage-group`, `--ca`
  (a PEM certificate authority to trust for the server) and `--identity`
  (for cloned virtual machines whose system id is not unique). Joining
  again from the same directory replaces the credential and keeps the
  machine's identity.
- **`run`** opens a session and works until it is stopped. `--grace-seconds`
  (10) is how long an attempt asked to stop has before it is killed;
  `--container-engine auto|podman|docker|none`; `--virtual-machines
  auto|none`; `--bundles` the directory
  of input bundles; `--log-buffer-bytes` the most output of one attempt
  kept while the server cannot be reached (older output is dropped first,
  and the log says how much). Only one `run` works from a directory at a
  time.
- **`status`** reads the credential file and the status file `run` keeps,
  and asks whether the server answers.
- **`leave`** deletes the credential. With `--operator-token` (or
  `PAAPEOS_TOKEN`) it first removes the machine on the server; otherwise an
  operator does. It refuses while `run` works from the same directory.

Exit codes: `0` stopped, `1` an error, `3` the server refuses the machine's
credential (it was removed, or joined again elsewhere: a service manager
should not restart it; it needs a new enrolment), `130` a second signal
stopped it at once.

## Its directory

`--dir` or `PAAPEOS_AGENT_DIR`, else the system's per-user data directory:

| System | Default |
|---|---|
| Linux and other Unix | `$XDG_DATA_HOME/paapeos-agent`, or `~/.local/share/paapeos-agent` |
| macOS | `~/Library/Application Support/paapeos-agent` |
| Windows | `%LOCALAPPDATA%\paapeos-agent` |

| Path | What |
|---|---|
| `state.toml` | the server, the machine's id and **its credential**. Written atomically, mode `0600` on Unix (the directory `0700`); the agent refuses a state file that others can read. On Windows it relies on the per-user directory's permissions (only the user, administrators and the system), which the agent does not change: keep the directory out of shared locations. |
| `status.json` | what `run` is doing, for `status` |
| `run.lock` | held while `run` works |
| `work/` | one scratch directory per attempt, removed when it ends (and all of them when `run` starts) |
| `secrets/` | one file per secret a task may name (see below) |
| `bundles/` | input bundles, `sha256-<hex>.tar` |

## How attempts run

An attempt runs only after the server accepted its start, in its own
scratch directory, with its inputs checked first.

- **Process runner** (always offered): the command runs directly, never
  through a shell; a name without a path is looked up in the agent's own
  `PATH`, never the task's (a task's `PATH` only reaches what its program
  starts), and refused when it is not there. It runs from a minimal
  environment (`PATH`, `HOME`, the user and
  locale variables, and on Windows the variables the system needs), plus the
  task's own variables and `PAAPEOS_TASK`, `PAAPEOS_ATTEMPT`,
  `PAAPEOS_SCRATCH`; `TMPDIR`, `TEMP` and `TMP` point into the scratch
  directory. On Unix it is the leader of its own process group, so stopping
  it stops every process it started. It enforces only the time limit.
- **Container runner** (offered when `podman` or `docker` is on the `PATH`,
  answers, and runs Linux containers): it announces the system and
  architecture its containers run on, from the engine's `info` (Linux in a
  virtual machine on macOS or Windows), and the scheduler compares a
  task's `os` and `arch` with those. The container gets the scratch
  directory as `/work`,
  `--cpus` and `--memory` from the task's requirements, `--network none`
  when the task must have no network, and the GPUs it holds. Variables
  reach it through an environment file only the agent's user can read,
  beside the scratch directory and removed with the attempt; never through
  the environment of the engine's own command, which runs on the machine
  outside the container (a task's `LD_PRELOAD` would load into it), nor its
  command line. It enforces processor, memory, time and network, not disk.
- **Virtual machine runner** (offered on Linux and macOS when QEMU for the
  machine's own architecture answers): each attempt is one QEMU process,
  started from a cloud image named by its digest and never written. The
  scratch directory goes in as a tar archive on a disk, `/work` is a disk of
  the size the task asked for, and the output comes through a virtio port of
  its own. Variables are only in the seed volume cloud-init reads, beside the
  scratch directory and removed with the attempt. It enforces every limit.

A task whose isolation is `required` is refused (`limit_unavailable`) when
its runner cannot enforce every limit it asks for; it never runs
unenforced. With `best_effort` it runs with the limits its runner
enforces.

**Leases.** Every heartbeat renews the leases of what the agent holds,
counted from when the heartbeat was sent. When a lease runs out (the server
cannot be reached, or does not renew it), the agent kills the attempt's
whole process tree and reports it `fenced`, never as a success. A
heartbeat's answer may also fence an attempt (killed, nothing reported) or
cancel it (asked to stop, then killed after the grace period, reported
`cancelled`). The server takes a report only for the attempt it still
considers current; the agent forgets one it refuses.

**Stopping.** On Ctrl-C or SIGTERM the agent stops asking for work, asks
what runs to stop (SIGTERM to its process group on Unix), kills what is
left after the grace period, reports those attempts `fenced`, and exits. A
second signal exits at once.

**Inputs** are immutable and named by their content. A bundle is a tar
archive looked up in the bundle directory by its SHA-256; the agent hashes
its copy and refuses the attempt (`input_mismatch`) before unpacking or
running anything when it does not match. The protocol has no route to
download a bundle from the server yet: bundles reach a machine through its
bundle directory (a shared mount, say). A git input is fetched with the
machine's `git` over `https`, `http`, `ssh` or `git` and checked out by its
full commit id, which is checked after the checkout.

**Secrets.** A task names a secret; its value never travels. The agent
reads it from `secrets/<name>` (a trailing line break dropped; on Unix a
file that others can read is refused) and passes it in the environment.
Secret values, values marked sensitive and the machine's credential are
replaced by `[redacted]` in the output the agent sends, even when the task
prints one across two writes (output that ends with the beginning of such
a value waits for the rest). That is best effort: a value of fewer than
four bytes, or one the task transforms (encodes, reverses, prints in parts
with other output between them), gets through.

**GPUs** are detected without a vendor library: NVIDIA GPUs on Linux, from
the driver's files (`/proc/driver/nvidia/gpus/*/information`), each named
by its UUID. Elsewhere the list is empty, and the machine takes no task
that asks for a GPU. An attempt finds the GPUs it holds in `PAAPEOS_GPUS`,
and `CUDA_VISIBLE_DEVICES` and `NVIDIA_VISIBLE_DEVICES` show it only those.

## Security

Submitting a task is running a command on a machine of the pool, so only
operators may do it. On the machine:

- Run the agent as **a dedicated unprivileged user**. Tasks run as that
  user and can read what it can, including its credential file (the agent
  keeps the credential out of their output, but cannot keep it from a task
  that reads the file). The container runner keeps tasks away from the
  agent's directory; the process runner does not.
- Membership of the `docker` group is equivalent to root on the machine;
  prefer rootless Podman for the container runner.
- Use `https`. Over plain `http` whoever controls the network can read the
  machine's credential and send it work; the agent warns.
- The agent never logs a credential, an enrolment token or a sensitive
  value.

## Running it as a service

`paapeos-agent install` installs it as a service of the system (systemd or
`OpenRC` on Linux, launchd on macOS, a Windows service) and joins the pool;
`paapeos-agent uninstall` removes it. With `install --upgrades patch` (Linux
with systemd) it upgrades itself when the server asks: the agent only writes
a request, and `paapeos-agent upgrade`, run as root by systemd, checks the
release's signature and the owner's limit
([ADR 53](../../docs/adr/0053-agent-upgrades.md)). With `install
--security-updates` another such helper, which takes no input, installs the
system's security updates when the server asks
([ADR 56](../../docs/adr/0056-machine-packages.md)). See
[deploy/agent](../../deploy/agent/README.md) and the
[`paapeos-service`](../paapeos-service/README.md) crate.
