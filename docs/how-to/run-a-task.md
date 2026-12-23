# How to run a task on the pool

A task is a command, a container or a virtual machine that runs on one machine of the pool.
You say what it needs; the scheduler picks the machine. This guide covers
allowing it, submitting it, following it, and what to do when it waits or
its outcome is not known. Every option is in the
[command line reference](../reference/cli.md#paapeos-tasks-listrunshowlogsartifactscancelretry);
the API is in the [machine pool API](../reference/pool-api.md).

## Before you start

- The pool is on and at least one machine has joined
  ([enrol a machine](enroll-a-machine.md)).
- You have an operator's token. Viewers read tasks but cannot submit them.

## 1. Allow it with a profile

Every task names a profile of the server's configuration, which says what
it may run and how big. Nothing runs that no profile allows:

```toml
[pool.profiles.tests]
commands = ["cargo", "make"]          # programs, compared exactly
images = ["registry.example.org/ci/*"] # images: exact, or a prefix ending in *
runners = ["process", "container"]
max_cpu_millis = 8000
max_memory_bytes = 17179869184         # 16 GiB
max_timeout_seconds = 7200
machine_labels = { trust = "builds" }  # operator labels a machine must have
secrets = ["registry"]                 # secrets its tasks may name
isolation = "best_effort"
```

`machine_labels` keeps the profile's tasks on machines an operator
labelled (`paapeos pool label <id> trust=builds`); a machine's own `self.*`
labels never count. `free_form = true` allows any command or image: keep
such a profile to people you trust. Check and restart after a change
(`paaped --config config.toml --check`). Every key:
[configuration](../reference/configuration.md#poolprofilesname).

## 2. Submit it

```sh
paapeos tasks run --profile tests --cpu 4 --memory 8G --timeout 30m -- cargo test --locked
```

What follows `--` runs as it is, with no shell: pipes, `&&` and `*` are not
interpreted. The command checks the request the way the server will, so a
mistake fails at once (exit code 2) and a refusal of the profile says which
rule (exit code 3). It prints the task's id. Add `-f` to follow its output
until it ends; the command then exits 0 only if the task succeeded.

The same from the web interface: **Pool**, then **New task**. From a script:
`POST /api/v1/tasks` ([body](../reference/pool-api.md#post-apiv1tasks)).

### Say what it needs

| Need | Option |
|---|---|
| Processors, memory, scratch disk, time | `--cpu 2` (or `0.5`, `1500m`), `--memory 4G`, `--disk 20G`, `--timeout 2h` |
| An architecture or a system | `--arch arm64`, `--os linux` |
| GPUs | `--gpu 1`, with `--gpu-vendor nvidia` and `--gpu-memory 16G` |
| A label the machine must have | `--label trust=builds` (an operator's) or `--label self.tool.cargo=1.100` (what the machine says of itself) |
| A machine it would rather have | `--prefer self.zone=attic`: only breaks a tie between machines that score the same, never pulls work onto a busier one |
| A runner | `--runner process`, `--runner container`, `--runner cluster` or `--runner vm` |
| Its limits enforced | `--isolated`: only on a runner that enforces every limit it asks for (it waits otherwise) |
| No network | `--no-network`: only on a runner that cuts it (containers and virtual machines) |

Never name a machine. To keep work near its data, label the machines that
have the data and use `--prefer`, or `--label` if it must run there.

### Run a container

```sh
paapeos tasks run --profile tests --image registry.example.org/ci/rust:1.90 --cpu 4 --memory 8G -- cargo test --locked
```

With `--image`, what follows `--` replaces the image's program. The
container runner limits processors, memory and time, and the network with
`--no-network`; its scratch directory is `/work`. Pin images by digest
(`image@sha256:...`) so every attempt runs the same thing.

### Run a virtual machine

For a program that needs a kernel of its own, or that nobody has read. The
machine needs QEMU (`qemu-system-x86` on Debian and Ubuntu; `qemu-system-arm`
and `qemu-efi-aarch64` for 64-bit ARM), and its agent's account must be
allowed to use `/dev/kvm`
([the details](../reference/agent.md#virtual-machines)).

`--disk` is the size of `/work`, and all that is reserved. The machine also
writes, while the task runs, the archive of its inputs, what the guest changes
in its own system, and the archive of the files it keeps: leave free, besides
the inputs, the virtual size of the image (`qemu-img info` shows it) and three
times `/work`.

1. Download a cloud image that has cloud-init and starts with a BIOS (UEFI on
   ARM), and check it as its project says. Alpine's `nocloud` images and
   Debian's `genericcloud` ones work.
2. Send it to the server, which keeps it under the digest it prints. It takes
   images up to `[pool] bundle_bytes` (1 GiB unless set):

   ```sh
   paapeos pool bundles add nocloud_alpine-3.23.4-x86_64-bios-cloudinit-r0.qcow2
   ```

   The server removes what no task used for `[pool] bundle_days`; the machines
   that ran one keep it. A larger image goes by hand into the `images`
   directory of each agent, as `sha256-<digest>.qcow2`.
3. Allow it in a profile, by that digest:

   ```toml
   [pool.profiles.sealed]
   vm_images = ["sha256:39fc293200534b03cf805620a099f2f68265220215434fde687536f67a955bc3"]
   network = false
   ```

4. Run something:

   ```sh
   paapeos tasks run --profile sealed --no-network --isolated --disk 2G -f \
     --vm-image sha256:39fc293200534b03cf805620a099f2f68265220215434fde687536f67a955bc3 \
     -- uname -a
   ```

The program runs as the machine's administrator in `/work`, where its inputs
are. The start of the system counts in its `--timeout`: about ten seconds for
Alpine. Everything but its output and the files it keeps is thrown away.

### Give it inputs

Inputs are named by their content and checked by the agent before the task
starts; a mismatch fails the task, since the same content would be
fetched anywhere.

- A git commit, by its full id, checked out in the scratch directory (or
  in a path under it):

  ```sh
  paapeos tasks run --profile tests \
    --git https://git.example.org/team/app.git#0123456789abcdef0123456789abcdef01234567#src \
    --workdir src -- cargo test --locked
  ```

  The machine needs `git`, and access to the repository.
- A directory of your computer:

  ```sh
  paapeos tasks run --profile tests --input-dir ./app#src --workdir src \
    -- cargo test --locked
  ```

  What it holds is packed into a tar archive (links stay links; nothing is
  left out, so leave build outputs and secrets elsewhere), sent to the
  server if it does not have it, and unpacked on the machine, here under
  `src`. The same content has the same digest and is sent once. Without
  `#path` it is unpacked at the top of the scratch directory.
- A bundle, a tar archive named by its SHA-256:
  `--bundle sha256:<64 hex>` (or `#path`). Send one to the server with
  `paapeos pool bundles add <file>`; the machine downloads it. An agent
  looks first for `sha256-<hex>.tar` in its bundle directory, so bundles on
  a storage the machines mount (start their agents with `--bundles`
  pointing there) are not downloaded.

### Pass values and secrets

- `--env NAME=VALUE`: a plain variable, visible to anyone who reads the
  task.
- `--sensitive-env NAME`: the value is taken from your own environment
  (not the command line), kept out of every read of the task and redacted
  from its output on a best-effort basis. It does travel to the machine.
- `--secret NAME=SECRET`: the machine fills `NAME` from its own secret
  `SECRET` (`secrets/<SECRET>` in its agent's directory, or the cluster's
  Secret); the value never travels. The profile must list the secret.

Redaction is best effort: a value shorter than four bytes, or one the task
encodes or transforms, gets through. Do not print secrets.

## 3. Choose what happens if it fails

- `--retry never` (the default): if its machine is lost while it runs,
  nobody knows whether it did its work, so it stops at
  `attempt_uncertain` and waits for you. A failed attempt fails it.
- `--retry idempotent`: running it twice does no harm, so after a failed
  or uncertain attempt it runs again, up to `--max-attempts` (3).

A task whose attempt never started (the machine did not fetch it, or
refused it) goes back to the queue either way, but for an input that does
not match, which fails it. `--priority interactive`,
`normal` or `batch` orders the queue; a waiting task climbs one class every
ten minutes, so nothing waits forever. `--idempotency-key KEY` makes
submitting again with the same key give back the same task, for scripts
that may submit twice.

## 4. Follow it

```sh
paapeos tasks list --active
paapeos tasks show 42
paapeos tasks logs 42 --follow
```

`show` has every attempt (machine, state, exit code, score) and what the
scheduler thought of every machine. `logs` has its output, attempt by
attempt; lines marked `[agent]` come from the agent (inputs checked,
killed, how much output was dropped). The server keeps `[pool]
task_log_bytes` of output per task (1 MiB), dropping the oldest. The
pool keeps output, not files: a task that makes something to keep must
upload it itself.

## When it waits

`paapeos tasks show <id>` says why, machine by machine:

| It says | Do |
|---|---|
| `no label trust=builds`, or `label trust=..., needs builds` | label a machine (`paapeos pool label <id> trust=builds`), or drop the requirement |
| `memory: needs 64 GB, lends at most 32 GB` | it never fits there: ask for less, or add a machine big enough |
| `memory: needs 8.0 GB, 2.0 GB free` | wait: it runs when an attempt there ends |
| `cannot enforce network` | drop `--isolated`, or add a machine whose runner enforces it (containers and virtual machines) |
| `no runner that can run it` | install Podman or Docker (or QEMU, for a virtual machine) on a machine, or change `--runner` |
| `amd64, needs arm64` | add a machine of that architecture or system, or drop `--arch`/`--os` |
| `offline`, `late to answer`, `draining` | bring the machine back, or `paapeos pool resume <id>` |
| `not heard from since the server started` | wait for its next heartbeat |
| `held for task 17` | a task that waited long keeps the machine; this one runs elsewhere or after it |

## When its outcome is not known

A `never` task in `attempt_uncertain` lost its machine while it ran. Look
at what it was doing (its output, the machine, what it writes to), then:

```sh
paapeos tasks retry 42    # run it again, knowing it may already have done its work
paapeos tasks cancel 42   # or give up
```

## Cancel it

```sh
paapeos tasks cancel 42
```

A task that waits ends at once. One that runs ends when its machine
confirms it stopped it (after its grace period); if the machine is never
heard from again, it ends `cancel_uncertain`.
