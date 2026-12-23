# Add a machine to the pool and run your first task

In this tutorial you turn on the machine pool of a paapeOS server, add a
second computer to it, run a small task there, and watch how the scheduler
chose that computer. It takes about twenty minutes.

You will need:

- a running paapeOS server you can configure and restart (from
  [the Compose tutorial](first-deploy-compose.md), say), reached here at
  `https://paapeos.example.org`;
- the `paapeos` command on your own computer
  ([install it](../how-to/use-the-cli.md#install-it));
- a second computer with Linux, macOS or Windows that reaches the server:
  a laptop will do. It needs no open port.

## 1. Turn the pool on

Running a task runs a command on a machine, so the pool needs token
sign-in. If your server is still in open mode, create an operator token
for yourself first:

```sh
paaped token new --name me --role operator
```

(With Compose: `docker compose run --rm paapeos token new --name me --role operator`.)
Keep the token it prints in your password manager. Then add to the
server's `config.toml` the token's entry that the command printed, and the
pool, with one profile:

```toml
[auth]
mode = "token"

[[auth.tokens]]
name = "me"
role = "operator"
sha256 = "<the hash printed by paaped token new>"

[state]
path = "/var/lib/paapeos/paapeos.redb"

[pool]
enabled = true

[pool.profiles.hello]
commands = ["hostname"]
max_cpu_millis = 1000
max_memory_bytes = 536870912
max_timeout_seconds = 3600
```

A **profile** is what an operator allows. This one lets a task run only
the program `hostname` (which Linux, macOS and Windows all have), asking
for at most one processor, 512 MiB and an hour, which are also what a task
asks for when it does not say. Every task names a profile, and gets nothing
it does not allow. `[state] path` keeps the pool's machines
and tasks across restarts; it must be somewhere the server can write. The
file of the Compose tutorial already has this `[state]` section, over a named
volume of `compose.yaml`: keep that one and leave this one out.

Check the file and restart the server:

```sh
paaped --config config.toml --check
```

Then sign in from your computer and look at the pool:

```sh
paapeos login --url https://paapeos.example.org
paapeos pool
```

It says the pool has no machine yet.

## 2. Create an enrolment token

```sh
paapeos pool enroll --note "my laptop"
```

```text
● Enrolment token created. It works once and expires 2026-01-01 13:00 UTC.

On the new machine, with paapeos-agent installed, run:

    PAAPEOS_ENROLMENT_TOKEN=paapeos_enrol_... paapeos-agent join --url https://paapeos.example.org && paapeos-agent run
```

The token (the `paapeos_enrol_...` part) lets one machine join, once,
within the hour. The server keeps only its hash.

## 3. Join from the second computer

On the second computer, get `paapeos-agent`: unpack the archive for its
system from the release (`paapeos-agent-<version>-<target>`), or build it
with `cargo install --locked --path crates/paapeos-agent` from a clone of
the repository.

Run what `paapeos pool enroll` printed, with the token in a variable
instead, so it stays out of the shell's history, and with a label:

```sh
export PAAPEOS_ENROLMENT_TOKEN='paapeos_enrol_...'
paapeos-agent join --url https://paapeos.example.org --label place=desk
paapeos-agent run
```

On Windows, in PowerShell, set it with
`$env:PAAPEOS_ENROLMENT_TOKEN = 'paapeos_enrol_...'` and run
`paapeos-agent.exe` the same way.

`join` describes the computer (processors, memory, disk, GPUs, system, the
runners it can offer), trades the token for a credential of the machine's
own and keeps it in a file only you can read. `run` starts working:
it sends a heartbeat with its load every ten seconds and waits for work.
Leave it running in that terminal.

## 4. See the machine

Back on your computer:

```sh
paapeos pool machines
```

Your laptop is there, `online`, with its id, architecture, system,
processors and memory, and what it has free for tasks. Look at it in full,
by its id (the first machine is `1`):

```sh
paapeos pool show 1
```

Notice the label `self.place = desk`. You gave it with `--label place=desk`,
and the agent put it under `self.`: it is what the machine says of itself,
and no policy trusts it. Only the labels an operator gives can be required
by a profile.

## 5. Run a task

```sh
paapeos tasks run --profile hello --cpu 0.1 --memory 32M -f -- hostname
```

The task never names a machine. It says what it needs (a tenth of a
processor, 32 MiB), and the scheduler picks a machine that has it. `-f`
follows its output: after a heartbeat or two you see your laptop's host
name, and the command ends with `succeeded`.

In the terminal of the second computer, the agent logged the attempt it
ran.

## 6. See why it went there

```sh
paapeos tasks list
paapeos tasks show <the task's id>
```

`show` lists every attempt (here one, on your laptop, with exit code 0)
and what the scheduler thought of every machine: a score made of the
**slack** (how much of the machine stays free after the task), the
**spread** (how few attempts it runs), a **GPU** penalty and **locality**.
With one machine the choice was easy; with several, the highest score
wins, and you can always see why.

## 7. Ask for something the machine cannot give

```sh
paapeos tasks run --profile hello --label trust=builds -- hostname
```

This task requires a label the laptop does not have. It waits:

```sh
paapeos tasks show <its id>
```

says, for your laptop, `no label trust=builds`. Give the machine the
label, as an operator:

```sh
paapeos pool label 1 trust=builds
```

Within a few seconds the task runs and succeeds. A label an operator gives
is one a profile may trust; a machine cannot claim it.

## 8. Take the machine out

```sh
paapeos pool drain 1
```

The laptop finishes what it runs and takes nothing new. Stop the agent
with Ctrl-C (what runs gets its grace period and is reported), then
remove the machine, which revokes its credential:

```sh
paapeos pool remove 1
```

## What you learnt

- The pool is off until an operator turns it on, and needs token sign-in.
- A machine joins with a single-use token and gets a credential of its own;
  it only ever connects out to the server.
- A task says what it needs and names a profile; the scheduler picks the
  machine and says why.
- What a machine says of itself (`self.*`) is never trusted; an operator's
  labels are.

Next:

- [Enrol a machine](../how-to/enroll-a-machine.md) for good, as a service
  on Linux, macOS or Windows.
- [Run a task](../how-to/run-a-task.md): requirements, containers, inputs,
  secrets, retries.
- [Build with the pool](../how-to/build-with-the-pool.md): Rust builds
  with a shared compiler cache.
- [The pool and its scheduler](../explanation/pool-and-scheduler.md): how
  it decides, and what happens when something fails.
