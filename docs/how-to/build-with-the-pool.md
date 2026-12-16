# How to build Rust code with the pool

The pool can compile and test code on whatever machines have room: the
fast desktop when it is idle, the ARM board for ARM builds, the server at
night. This guide runs `cargo` as a task, on machines of the right
architecture, and shares compiled crates between attempts and machines
with [sccache](https://github.com/mozilla/sccache), so a build does not
start from nothing every time. The same pattern works for any compiler
that sccache or a similar cache supports.

## Before you start

- The pool is on, and the machines that will build have joined
  ([enrol a machine](enroll-a-machine.md)).
- A cache server that every building machine reaches. This guide uses
  Redis, run wherever you like (it is a cache: losing it costs time, not
  data); sccache can also use an S3-compatible store or WebDAV, set by
  other variables in its documentation.
- The source is in a git repository the machines can fetch.

## 1. Decide where builds run

Builds run code from the repository (build scripts, procedural macros,
tests), so keep them on machines you are willing to run it on. Label those
machines as an operator; a machine cannot give itself an operator label:

```sh
paapeos pool label 3 trust=builds
paapeos pool label 5 trust=builds
```

## 2. Prepare the machines

There are two ways to run `cargo`; choose one per machine.

### With the process runner

The task runs as the agent's user, with its environment's `PATH` and
`HOME`. On each building machine, as that user, install Rust with
[rustup](https://rustup.rs) and sccache (`cargo install --locked sccache`),
then put `~/.cargo/bin` on the agent's `PATH`. With the systemd unit of
`deploy/agent`, whose user's home is `/var/lib/paapeos-agent`:

```sh
sudo systemctl edit paapeos-agent
```

```ini
[Service]
Environment=PATH=/var/lib/paapeos-agent/.cargo/bin:/usr/local/bin:/usr/bin:/bin
```

Restart the agent, and announce the tools when joining (they become
`self.*` labels, which tasks can ask for but no policy trusts):

```sh
paapeos-agent join --url https://paapeos.example.org --label tool.cargo=1.90 --label tool.sccache=1
```

Downloaded crates stay in that user's `~/.cargo` between attempts, so each
machine fetches a dependency once.

### With the container runner

The machine needs rootless Podman (or Docker) for the agent's user, and
the task names an image with Rust and sccache in it, built by you and
pinned by digest. Nothing else is installed on the machine, and the
container's limits on processors and memory are enforced. Every attempt
starts from the image, so crates are downloaded every time; a registry
mirror close to the machines helps.

## 3. Give the machines the cache's address

The cache's address carries its password, so it is a secret: it lives on
each machine and never travels with the task. On each building machine, as
the agent's user:

```sh
sudo -u paapeos-agent install -d -m 0700 /var/lib/paapeos-agent/secrets
sudo -u paapeos-agent sh -c 'umask 077; cat > /var/lib/paapeos-agent/secrets/sccache-redis'
```

Paste `redis://:<password>@cache.example.org:6379` and end with Ctrl-D.
The agent refuses a secret file that others can read. On Windows the file
is `secrets\sccache-redis` in the agent's directory.

## 4. Allow it with a profile

In the server's configuration:

```toml
[pool.profiles.rust-builds]
commands = ["cargo"]
images = ["registry.example.org/ci/rust-sccache@sha256:*"]
machine_labels = { trust = "builds" }
secrets = ["sccache-redis"]
max_cpu_millis = 16000
max_memory_bytes = 34359738368      # 32 GiB
max_disk_bytes = 107374182400       # 100 GiB
max_timeout_seconds = 7200
```

`machine_labels` keeps these tasks on the machines you labelled, whatever
a task asks for. Check and restart: `paaped --config config.toml --check`.

## 5. Run the build

```sh
COMMIT=$(git rev-parse HEAD)
paapeos tasks run --profile rust-builds --name app-test --kind build \
  --cpu 8 --memory 16G --disk 30G --timeout 1h \
  --label self.tool.cargo=1.90 \
  --git "https://git.example.org/team/app.git#$COMMIT#src" --workdir src \
  --env RUSTC_WRAPPER=sccache \
  --secret SCCACHE_REDIS_ENDPOINT=sccache-redis \
  --retry idempotent -f \
  -- cargo test --locked --workspace
```

- `--git` fetches that exact commit into the scratch directory and checks
  it before anything runs; a branch name is refused, since it can move.
- `--env RUSTC_WRAPPER=sccache` makes cargo compile through sccache, and
  `--secret` gives sccache the cache's address from the machine's own
  secret.
- `--retry idempotent`: a build can safely run twice, so if its machine is
  lost it runs again elsewhere instead of waiting for you.
- `--disk` is what the target directory needs; the scheduler counts it,
  though the process runner does not enforce it.

In a container instead, name the image and leave out the tool label:

```sh
paapeos tasks run --profile rust-builds --name app-test --kind build \
  --image registry.example.org/ci/rust-sccache@sha256:<digest> --runner container \
  --cpu 8 --memory 16G --disk 30G --timeout 1h \
  --git "https://git.example.org/team/app.git#$COMMIT" \
  --env RUSTC_WRAPPER=sccache --secret SCCACHE_REDIS_ENDPOINT=sccache-redis \
  --retry idempotent -f \
  -- cargo test --locked --workspace
```

The container starts in `/work`, its scratch directory, where the commit
is checked out; what follows `--` replaces the image's own program.

## 6. Build for every architecture

The pool never cross-compiles for you; it finds a machine of the
architecture you ask for. Submit one task per target, each pinned only by
its needs:

```sh
for arch in amd64 arm64; do
  paapeos tasks run --profile rust-builds --name "app-release-$arch" --kind build \
    --arch "$arch" --os linux --cpu 4 --memory 8G --disk 20G \
    --git "https://git.example.org/team/app.git#$COMMIT#src" --workdir src \
    --env RUSTC_WRAPPER=sccache --secret SCCACHE_REDIS_ENDPOINT=sccache-redis \
    --retry idempotent --priority batch \
    --idempotency-key "app-release-$arch-$COMMIT" \
    -- cargo build --release --locked
done
```

`--idempotency-key` makes running the loop again (from a scheduled job,
say) give back the same tasks instead of building the commit twice.
`--priority batch` lets interactive work go first; a batch task climbs a
class every ten minutes it waits, so it is never starved.

## 7. Check the cache works

Measure rather than assume: run the same task twice and compare the
times. sccache reuses an entry only for the same compiler, the same
arguments and, for Rust, the same paths, so a container, whose scratch
directory is always `/work`, gives every machine the same paths, while the
process runner gives each attempt a directory of its own.

sccache also runs a server process of its own on the machine. When an
attempt ends, the agent stops what the task left running in its process
group (on Unix; on Windows, the descendants it finds), so the server
usually lives only as long as the attempt that started it.

## Keeping what a build made

The pool keeps a task's output text (`paapeos tasks logs <id>`), not its
files: the scratch directory is removed when the attempt ends. A build
that must keep an artefact uploads it itself as one of its steps: to a
package registry, a container registry or an object store, with a
credential given as a secret.
