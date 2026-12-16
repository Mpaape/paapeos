# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.10.0] - Unreleased

### Added

- **Single sign-on with any OpenID Connect provider** ([ADR 17](docs/adr/0017-single-sign-on.md), [tutorial](docs/tutorials/sign-in-with-an-identity-provider.md)), off by default: `[auth] mode = "oidc"` and an `[auth.oidc]` section (issuer, client id, the client secret from a file, the role claim and the groups that make an operator or a viewer; anyone in no listed group is refused). The sign-in page gets "Sign in with <provider>" (English, Spanish, Portuguese) next to the token form. paapeOS uses the authorization code flow with PKCE, a state bound to the browser and used once, a nonce, and checks the provider's metadata, the RFC 9207 issuer of the answer, and the ID token's signature (asymmetric algorithms only, keys from the provider's key set, refreshed on rollover at most once a minute), issuer, audience, authorized party, expiry and `at_hash`; it can read the userinfo endpoint too. A sign-in opens the same session a token opens: remembered or not, on the Devices page, revocable, and able to approve `paapeos login` (operator only within five minutes of signing in at the provider). The provider can end sessions with a back-channel logout (`POST /login/sso/logout`), and signing out offers a link to sign out at the provider too. API tokens, device credentials and the pool's machines work as before in the new mode. `paaped --check` checks the section and reads the secret file. Refused sign-ins are audited as `sso.sign_in`.
- How to put the apps paapeOS lists behind the same provider, with their own OpenID Connect or forward authentication at the reverse proxy: [how-to](docs/how-to/put-apps-behind-the-same-provider.md). paapeOS does not become an identity provider.
- `paapeos_core::identity` (the provider's documents and the `IdentityProvider` port), `paapeos_app::sso` (the use case) and `paapeos_providers::oidc` (the adapter over HTTPS). Signatures are checked with RustCrypto crates (`rsa`, `p256`, `p384`, `ed25519-dalek`).
- **The machine pool** ([ADR 9](docs/adr/0009-machine-pool-and-scheduler.md), [ADR 10](docs/adr/0010-agent-protocol.md), [the pool and its scheduler](docs/explanation/pool-and-scheduler.md)), off by default: `[pool] enabled = true`, which needs `[auth] mode = "token"`. A machine of any architecture and system joins with a single-use enrolment token (kept as a hash, valid one hour by default) and gets a credential of its own, of the new role `machine`, which reaches only the machine routes, about that machine. A task says what it needs (processor, memory, scratch disk, time, architecture, system, GPUs, required and preferred labels, runners, `isolation = "required"` or `"best_effort"`, network) and the operator's profile it runs under (`[pool.profiles.<name>]`: the commands or images it may run, the most it may ask for, its runners, secrets and the operator labels a machine must have); it never names a machine. Labels under `self.` are what a machine says of itself, and no profile trusts them.
- Tasks and their attempts. An attempt has a generation and a lease that heartbeats renew; every call about it carries a fencing token (task, generation, machine, the agent's incarnation), and only the task's current attempt is heard: a late result is refused and audited. A machine that stops answering makes its running attempt `uncertain`, never failed; once the lease and its margin have passed, a task whose retry policy is `never` (the default) waits for an operator (`attempt_uncertain`: retry or cancel) and an `idempotent` one runs again, up to `max_attempts`. After a restart the server moves the deadlines by the time it was down, waits for each machine's next sample before placing anything there, takes the results agents send again and fences what it does not know. Inputs are immutable and named by their content (a tar bundle by its SHA-256, a git commit by its full id), and the agent checks them before anything runs.
- The scheduler, a pure function of `paapeos-core` (`pool::schedule` for one task, `pool::plan` for the queue): it filters the machines (online and heard since the server started, not draining, architecture, system, a runner for the spec that enforces the limits a task requires, labels, room after every commitment), keeping every reason, then scores the rest by the slack they keep and how few attempts they run, with a penalty for taking free GPUs a task does not need; preferred labels only break ties, then the lowest id. Capacity stays committed until an attempt is final, samples are numbered and an older one is ignored, GPUs are reserved by device id, the disk of a storage group is counted once, and every reservation is a compare-and-swap on the task's and the machine's versions, so two schedulers never book one slot. Three priority classes with aging, backfill, and a machine held for a task that waited too long; no preemption. `GET /api/v1/tasks/{id}` shows what the scheduler thought of every machine, with the parts of each score.
- Nineteen routes under `/api/v1/pool` and `/api/v1/tasks`, declared in the route catalog, with their bodies in `paapeos_core::api::pool` and refusals by kind (`disabled`, `invalid`, `policy`, `enrolment`, `not_current`, `old_incarnation`, `state`, `conflict`, `not_found`); operators create enrolment tokens, submit, cancel and retry tasks, and drain, label and remove machines, all audited; viewers read, always redacted. `[pool]`, `[pool.timing]` and `[pool.profiles.<name>]` in the configuration; machines, tasks, attempts and their output in redb (`[state] path`) or in memory. Reference: [docs/reference/pool-api.md](docs/reference/pool-api.md), checked by a test against the catalog and, for every example body, against its type.
- `paapeos-agent`, the machine agent (new crate, [docs/reference/agent.md](docs/reference/agent.md)): `join`, `run`, `status`, `leave` and `facts`, for Linux, macOS and Windows. It announces the machine's processors, memory, disk, GPUs (NVIDIA on Linux, by UUID), system and runners (`process`, which enforces time; `container`, through Podman or Docker, which also enforces processor, memory and network), sends heartbeats with numbered samples, asks for work by long poll, kills an attempt's process tree when its lease runs out and reports it `fenced`, sends output in numbered pieces with secret values redacted (best effort), fills secrets from its own files, and keeps its credential in a file only its user can read. It only connects out, so a machine behind NAT joins. Exit code 3 when the server refuses its credential. `deploy/agent` has a systemd unit and notes for launchd and Windows.
- `paapeos pool` (`machines`, `show`, `enroll`, `drain`, `resume`, `label`, `remove`) and `paapeos tasks` (`list`, `run`, `show`, `logs`, `cancel`, `retry`), and a Pool tab in the terminal interface ([docs/reference/cli.md](docs/reference/cli.md)); `paapeos-client` covers every route of the pool; the MCP read tools `pool_machines` and `tasks`.
- The machine pool's web page (`/pool`, module `pool` in the navigation): cards with the machines online, the processors and memory free now and the tasks waiting, running and failed; a table of machines (architecture and system, CPU and memory meters, what is free after reservations, tasks, labels, state, last contact, a drain or resume button for operators) and tables of active and recent tasks (state, machine, attempts, how long it ran, when it was submitted, why one waits). Each task has a page (`/pool/tasks/{id}`) with its attempts, the scheduler's verdict on every machine with the parts of each score, its output by attempt (sensitive values hidden, best effort, as the page says) and, for operators, cancel and run-again buttons. Operators get two forms: "Enrol a machine" (`/pool/enrol`), which creates a single-use token and shows the one-line `paapeos-agent join` command, and "New task" (`/pool/tasks/new`), which submits a task under a `[pool.profiles]` profile. With the pool off, every pool page says "Not configured" and how to turn it on. Texts in English, Spanish and Portuguese; tables become cards and forms one column on phones.
- Screen blocks for asking a person for something and for program output, usable by any module: `Block::Form` (fields of type text, number, lines, choice and hidden, in groups, with an error per field and one for the whole form), `Block::Log` (lines tagged output, error or system), `Cell::Open` and `Card::target`, which lead to a place inside paapeOS by a `Target` (a module, a task, the task form, the enrolment form) so the kernel never writes a route, and the commands `create_enrolment`, `submit_task`, `cancel_task`, `retry_task` and `drain_machine`. `paapeos_core::presentation::forms` reads and checks what a form sent with the same rules on every front end. Documented in [docs/reference/blocks.md](docs/reference/blocks.md).
- `POST /actions/command`: the web's one route for every command and form of a screen but the restart, with a browser session and its CSRF token; it answers with a redirect to what changed, the form again with what is wrong (422) or the refusal.
- Copy buttons next to things to copy (the enrolment command, configuration snippets), shown by the page's one script only when the browser can copy ([ADR 11](docs/adr/0011-copy-buttons.md)); without script the text is still there to select.
- The machine pool can run container tasks on a Kubernetes cluster without an agent on its nodes (`[pool.kubernetes]`, off by default, [docs/how-to/use-kubernetes-nodes-as-machines.md](docs/how-to/use-kubernetes-nodes-as-machines.md)). The cluster's ready nodes join the pool as machines of origin `cluster` with the `cluster` runner, what they offer read from their allocatable resources, the other pods' requests and, when served, the metrics API; a host that runs the agent and is a node is one machine with both runners. The scheduler of paapeOS still picks the node: each attempt is one Job, created suspended, pinned by a required node affinity, with requests equal to limits and `backoffLimit: 0`, released once its Secret is in place, and whose deadline is the attempt's lease, pushed ahead only while the server follows it. Every pass reconciles the cluster's Jobs with the store before anything is placed, after a restart too: what is not current, cancelled, uncertain or pending too long is stopped, and a Job that vanished ends its attempt as fenced, never as failed. The permissions it needs are in `deploy/kubernetes/pool-jobs.yaml`, applied by hand. Agents may no longer announce the `cluster` runner or labels under `self.cluster.`.
- Documentation of the pool: a tutorial ([add a machine to the pool](docs/tutorials/add-a-machine-to-the-pool.md)), how-to guides ([enrol a machine](docs/how-to/enroll-a-machine.md) on Linux, macOS and Windows, [run a task](docs/how-to/run-a-task.md), [build Rust code with the pool](docs/how-to/build-with-the-pool.md) with a shared sccache, [use Kubernetes nodes as machines](docs/how-to/use-kubernetes-nodes-as-machines.md)), references ([pool API](docs/reference/pool-api.md), [agent](docs/reference/agent.md)) and an explanation ([the pool and its scheduler](docs/explanation/pool-and-scheduler.md)).
- End-to-end tests of the pool in `crates/paaped/tests`: a real server and real agents. A task from submission to its output; placement by capacity; profiles and untrusted `self.*` labels; the acceptance tests of the contract, A1 (a partition: an idempotent task runs again elsewhere, a `never` task waits for an operator, the late result is refused), A2 (two schedulers over one free slot book it once; a one-slot machine never runs two attempts), A3 (a restart of the server after a reservation, after a dispatch, while the attempt runs and before its result is stored: it runs once and its result is kept) and A4 (a tampered input bundle is refused before anything runs); and one test for each edge case (a stale sample, an old incarnation, draining, a GPU device never shared, a second enrolment of the same machine, cancelling during a dispatch and while uncertain, required isolation that no machine can give, a shared storage group, aging, an idempotency key sent again).
- Releases carry `paapeos-agent` for the same five targets as `paapeos` (`paapeos-agent-<version>-<target>.tar.gz` and `.zip`), and CI builds and tests it on Linux, macOS and Windows.

### Changed

- 0.9.1's remembered devices and device sign-in, and 0.10's machine pool, meet in one release. The record of remembered devices, published in 0.9.1 as ADR 9, is now [ADR 12](docs/adr/0012-remembered-devices.md), since the main line's records took 9 to 11 (the machine pool's [ADR 9](docs/adr/0009-machine-pool-and-scheduler.md) and [ADR 10](docs/adr/0010-agent-protocol.md), and copy buttons' [ADR 11](docs/adr/0011-copy-buttons.md)); its text is unchanged but for one paragraph, marked in it, saying that the pool's machines hold no session. A state file of 0.9.0 gains the sessions table and the pool's tables when opened, one of 0.9.1 the pool's.
- A machine of the pool never holds a browser session or a device credential, sees or revokes one, or looks up, approves or denies a device asking to sign in: the routes refuse its credential, and the session and device sign-in use cases refuse the role `machine` too, which ranks below viewer and so passed "no higher than the approver's role". A person grants a new device only viewer or operator. A bearer token that starts with `paapeos_device_` is never tried as a machine's credential.
- The agent's `join` and `run` live in its library (`paapeos_agent::setup`), so the end-to-end tests run the same agent the binary runs.
- ADR 10 says what the agent does on Windows: it stops a task's descendants one by one (there is no job object yet), and keeps its credential in the user's own data directory without setting an access list itself.

### Fixed

- The container runner no longer puts a task's variables in the environment of the engine's own command, which runs on the machine outside the container: a task's `LD_PRELOAD` would have loaded a library of its inputs into it. They reach the container through an `--env-file` only the agent's user can read, beside the scratch directory and removed with the attempt, and the engine's command starts outside the scratch directory.
- A profile's `commands` could be bypassed by a task's `PATH` (`PATH=.` with a `cargo` of its inputs) or `LD_PRELOAD`. The process runner now looks a program named without a path up in the agent's own search path, before the task's variables apply, and refuses one it cannot find; a profile that is not `free_form` refuses a process task that sets `PATH`, `PATHEXT`, `ComSpec`, `GCONV_PATH` or a variable under `LD_` or `DYLD_`.
- An input could write outside its attempt's scratch directory through a symbolic link an earlier input made (a git checkout or a bundle with `link -> /elsewhere`, then an input at `link/x`), and so could a process's working directory. The agent now refuses a path that goes through a symbolic link, checks that what it created resolves inside the scratch directory, and copies bundles to a staging directory beside it, not in it.
- A task that must have no network (`network = false` in its profile, or asked) ran on a runner that cannot cut the network (the process runner, a Kubernetes node) unless its isolation was `required`. No network is now a limit every runner must enforce whatever the isolation (`Requirements::must_enforce`): the scheduler, the server's choice of runner and the agent all refuse a runner that cannot, and the task waits with the reason `isolation`.
- A task could be pinned to a machine by hand by requiring the label `self.cluster.node` that the cluster runner writes with a node's name. Requirements under `self.cluster.` (required or preferred) are now refused on submit, and `CLUSTER_LABEL_PREFIX` lives in `paapeos_core::pool`. A profile may also list the label keys its tasks choose machines by (`allowed_labels`).
- A task whose inputs took longer to fetch than `dispatch_timeout_seconds` (a large git clone) could never start: heartbeats did not keep a dispatched attempt, so the server gave it up while the agent prepared it, every time. A heartbeat that names a dispatched attempt now keeps it for `dispatch_timeout_seconds` more, and the agent counts a lease while it prepares, giving the attempt up when no heartbeat renewed it. `dispatch_timeout_seconds` must be at least `lease_seconds`.
- Attempts that never started used up `max_attempts`, against ADR 9: an agent restarting between fetching and starting an attempt, a lost answer or a refusal could leave a task `attempts_exhausted` without it ever running. A task now counts the attempts that started (`runs`, shown as "attempts started" on its page) against `max_attempts`; a start the machine then reports as never run is given back. A task no machine ever starts is out of attempts after 100 in all (`limits::GENERATIONS_MAX`).
- The scheduler gave a task back to the machine that had just refused it for want of something (git, a bundle, a secret, a runner), since it is deterministic and knew nothing of the refusal, until the task ran out of attempts, never trying another machine. A task now remembers the machines that refused it (`Task::refusals`); the scheduler leaves such a machine out with the reason `refused` while its agent is at the same start, for ten minutes at most, so the task goes elsewhere or waits in the queue saying why. The cluster runner, which fetches no inputs, no longer gets tasks with inputs (`RunnerKind::takes`), and the server and the scheduler share one choice of runner (`paapeos_core::pool::runner_for`).
- Two scheduling passes could overbook a shared storage group: a reservation compared only the version of the machine it chose, so two reservations on two members of one group, decided on different views, both committed (120 GiB of a 100 GiB storage). A reservation that takes scratch disk of a group now also moves every other member of the group in the same transaction (`lifecycle::storage_peers`).
- A scheduling pass worked out each machine's free capacity again for every waiting task, going through every attempt that holds capacity (and, for a storage group, through them again for every member), on the threads that answer heartbeats: 100 machines, 2000 tasks and 2000 attempts took seconds, and minutes with storage groups. A pass now keeps what is free on every machine and works it out again only for the machines a placement touches, the shared disk once per group, so it costs about tasks times machines; it runs on a blocking thread.
- Removing a machine settled its attempts and deleted it in two steps, so a pass in between could reserve on it what the settling had just given back, an attempt left pointing at a machine that no longer existed. The machine is now drained first (a pass that decided before loses its commit on the machine's version).
- The agent forgot a finished attempt's report, and gave up a start, when the server answered `conflict` (others changed the same records first; the server says to ask again): a `never` task that succeeded ended uncertain. A conflict is now asked again like an unreachable server (`PoolRefusalKind::is_transient`).
- A failed wait on a process the agent had already started was reported `refused` (nothing ran), so the server put a `never` task back in the queue though its process may have run. The agent now kills the tree and reports it fenced: what it did is not known.
- The agent measured a lease only on the monotonic clock, which stops while the machine sleeps: a laptop that woke after its lease ran on an attempt the server had already expired. A lease now runs out on the monotonic clock or on the wall clock, whichever says so first, looked at every second, and a heartbeat fences what ran out before it is sent.
- `POST /api/v1/pool/join`, which needs no sign-in, wrote two audit events for every call, the first before the token was checked, with an actor named after whatever machine name the caller sent: anyone on the network could fill the log, push the operators' events out of view and write in a machine's name. Joins refused before a token is proven are now counted and written at most once a minute as `anonymous`; a join that succeeds is written once, as the machine.
- Any enrolment token could take over any machine already in the pool: a join that announced an existing physical identity enrolled it again, revoked the machine's credential and settled what it ran, and the identity was in every viewer's machine list. Enrolling an existing identity again now needs proof, the machine's current credential (`JoinRequest.credential`, which the agent sends when it joins again from its directory, only to its server) or a token made for that machine (`CreateEnrolment.machine`, `paapeos pool enroll --machine <id>`); otherwise it is refused and the machine is untouched. Machine views show a fingerprint of the identity.
- A Kubernetes node was joined to the agent's machine of the same name when their physical identities differed, so the agent's capacity and GPUs counted for attempts pinned to another host's node. A node joins a machine by physical identity only; a node whose name another host has joins as a machine of its own, named `<node>-node`.
- The agent and the cluster runner each had a copy of the function that derives a host's physical identity, and the test meant to tie them compared one copy with itself: a change to either would have made one host two machines. Both now call `paapeos_core::pool::physical_identity`, whose output a test pins.
- The Kubernetes runner offered every allocatable GPU of a node, counting none that other pods requested: a reservation could get a device another workload held, its pod stayed pending, and the attempt ended fenced (a `never` task then waited for an operator though nothing ran). A node now offers only the devices other pods leave, and the ids the pool's attempts hold keep their place when that number changes.
- The agent only ever found NVIDIA GPUs on Linux, so a Windows or macOS machine, or one with another vendor's GPU, never took a task that asked for one, though the guides showed a Windows desktop with a GPU in the pool. `paapeos-agent join --gpu id=...,name=...,vendor=...,memory=...` declares the GPUs it cannot detect (kept in the state file); NVIDIA's variables are set for a declared NVIDIA GPU whatever the case of its vendor.
- The pool's refusal body was assembled by hand on the server while clients decoded `PoolRefusal`, and the query strings of `GET /api/v1/tasks` and `.../logs` were defined three times (server, client, CLI). The server now sends `PoolRefusalBody` (a `PoolRefusal` with `error`), and `TasksQuery` and `LogsQuery` in `paapeos_core::api::pool` are what the server reads and the client and CLI write.
- The agent's tests of leases, fencing, cancellation, an old incarnation, required isolation, no network and a tampered bundle ran only on Unix (they used `sh`), so CI never checked on Windows that the agent kills an attempt's whole process tree. They now run on every system: the task is the test binary itself, which starts a child and a grandchild, and each test checks that all three die.
- A task's `os` and `arch` were compared with the machine's even for the container runner, whose engine on macOS or Windows runs Linux in a virtual machine: a `--os linux` container never went to a Mac with Docker or Podman, and one without `--os` could go to an engine set to Windows containers. A runner now announces the platform its tasks run on (`platform` in the machine's `runners`; the agent reads it from the engine's `info`), the scheduler compares the task with the platform of the runner that would run it, and an engine that runs only Windows containers is not offered.

## [0.9.1] - 2026-12-15

### Added

- **Remember this device.** Browser sessions are kept in the state file (`[state] path`) behind a new `SessionStore` port, so they survive a restart. On `/login`, "Remember this device" makes a session renew itself as it is used, ending after `[auth] remember_idle_days` (30) without use and after `remember_max_days` (90, at most 400) in any case; unticked, a session lasts `session_hours` as before. With sessions in memory the page says so and offers nothing longer. Only SHA-256 digests of session secrets are stored. A browser's secret is replaced every 15 minutes of use; the replaced one is accepted 60 seconds more for other tabs, and coming back later ends the session (audited as `session.use`). A session ends when its token leaves the configuration, gets another hash or another role. A state file of 0.9.0 gains the sessions table when opened. [ADR 12](docs/adr/0012-remembered-devices.md), [how-to](docs/how-to/stay-signed-in.md).
- **Devices** (`/sessions`): the browsers and programs signed in, with the device, last use and end, "This device", "Sign out here" and "Revoke" for each other one; `GET /api/v1/sessions`, `DELETE /api/v1/sessions/{id}` and `paapeos sessions list|revoke`. Revoking is audited (`session.revoke`).
- **Sign in on a new device** by approving it from one already signed in, as in the OAuth 2.0 device authorization grant (RFC 8628): `POST /api/v1/device/code` and `POST /api/v1/device/token`, "Sign in from another device" on `/login` (`/login/device`) and "Approve a device" (`/device`), which shows the code, the device, where it asked from and when, and grants a role no higher than the approver's. The approval link comes with a QR code drawn as SVG on the server (crate `qrcodegen`, MIT). Codes last 10 minutes, work once and are kept as digests; requests are limited per address and per approver, and audited (`device.request`, `device.approve`, `device.deny`, `device.expire`). [How-to](docs/how-to/sign-in-on-a-new-device.md).
- `paapeos login` without a token, in a terminal, or with `--device`, shows a code to approve on another device, waits, and saves a credential of this device (`paapeos_device_…`) in the configuration file; `--prompt` asks for a token instead. `paapeos-client` gains `device_code`, `device_token`, `sessions` and `revoke_session`.
- `[server] public_url`, the address the approval links and their QR code start with; else the request's `Host` and `X-Forwarded-Proto`.
- `[server] trusted_proxies`, the reverse proxies allowed to say in `X-Forwarded-For` where a client is.

### Changed

- paaped serves with the peer's address (`into_make_service_with_connect_info`), so the approval page can say where a request came from.
- The session renewal never runs on what the service worker keeps (`/offline`, `/sw.js`, the manifest, `/assets/`), and an answer that carries a new session secret is `no-store`.

### Security

Fixes from a review of the sessions and device sign-in before the release:

- A copied session cookie could approve a "new device" and so leave behind a credential of its own that outlived the copied session. A session now records the session that approved it, and when that one is found copied or is revoked, the sessions it approved end with it (audited as `session.use`). Granting operator from `/device` needs the approver's token typed again.
- With "Remember this device" off, the cookie still had a `Max-Age` and outlived the browser, now across restarts too. It is a session cookie now, also when renewed, and the server still ends the session after `session_hours`. A browser approved from another device is remembered only when the approver ticks "Remember that device" (off by default); it was always remembered.
- One client could hold all 16 waiting device requests and keep device sign-in closed for everyone. At most 3 now wait from one address.
- The address shown on the approval page, and the key of the per-address limit, came from `X-Forwarded-For`, which a client writes itself. It is now the peer's address; `X-Forwarded-For` is read, from the right, only from `[server] trusted_proxies` (new, empty by default).
- Beyond 1024 sessions, any token signing in again and again (a viewer too) ended the least recently used sessions of everyone, without a trace. A token now keeps at most 32 sessions and ends only its own oldest, audited as `session.evict`; with 1024 open, a new session is refused. The role is checked before anything is removed.
- A device approved as viewer listed and could revoke the operator sessions of the token that approved it. A viewer now sees and revokes only its own token's sessions of its own role.
- `paapeos logout`, and a new `paapeos login`, removed the device credential from the file only; every copy of the file kept working on the server. They now revoke it with `DELETE /api/v1/sessions/{id}` first, and warn when they cannot.
- Signing in again in a browser left its previous session valid, out of sight of reuse detection. It is ended now, by token and by device sign-in.

### Fixed

- An approval was lost when the new device's session could not be opened (a full table, a store or audit log that failed); the device had to ask for a new code. The grant is now kept until the session opens, and the device is told to slow down meanwhile.

## [0.9.0] - 2026-12-15

### Added

- Releases carry the `paapeos` command ready to run: `paapeos-<version>-<target>.tar.gz` for `x86_64`/`aarch64-unknown-linux-musl` (static) and `x86_64`/`aarch64-apple-darwin`, and `paapeos-<version>-x86_64-pc-windows-msvc.zip`.
- The container image is published with an SBOM and SLSA build provenance (`mode=max`) and signed with cosign, keyless (Sigstore, through GitHub OIDC). `SHA256SUMS` covers every release file and is signed too (`SHA256SUMS.sigstore.json`). [docs/how-to/verify-a-release.md](docs/how-to/verify-a-release.md) shows how to check the checksums, the signatures, the SBOM and the provenance.
- `deny.toml` and a `cargo deny` job in CI: RustSec advisories and yanked crates fail, licenses must be permissive (MIT, Apache-2.0, BSD, ISC, Unicode, Zlib, MPL-2.0), duplicate versions warn, and crates.io is the only source.
- Dependabot proposes weekly updates for the cargo dependencies, the GitHub Actions and the base image of the Dockerfile.
- Documentation in the Diátaxis model, indexed in [docs/README.md](docs/README.md): tutorials (first deploy with Docker Compose, first deploy on Kubernetes, a first adapter), how-to guides (add a service, turn on token sign-in, allow the restart action, connect an agent over MCP, use the command line and terminal interface on Linux, macOS and Windows, install the app on a phone, run with systemd, install offline, update, publish a release), reference (every configuration key with its default, the HTTP API, the MCP tools, the command line, the adapters) and explanation (hexagonal architecture with a Mermaid diagram, UI in blocks, the security model, why Rust).
- Tests that fail when `docs/reference/api.md` leaves out a route of the catalog or lists one the server does not have, and when the Portuguese or Spanish README loses a section of the English one.
- ADRs 6 (command line and terminal interface), 7 (service registry) and 8 (MCP over plain HTTP), an index of records in `docs/adr/README.md` and a template.
- Open project files: `CODE_OF_CONDUCT.md` (Contributor Covenant 2.1), issue forms for bugs and features, a pull request template, and `CONTRIBUTING.md` with the commit convention and the checklist (fmt, clippy, test, doc).
- Every crate has a `README.md` (purpose, place in the architecture, a minimal example) that is also its crate documentation (`#![doc = include_str!("../README.md")]`), so the README examples run as doc-tests.
- Doc-tests for the main types and functions of `paapeos-providers`, `paapeos-app` and `paapeos-web`: `registry::build`, `registry::find`, `prometheus::parse_vector`, `alertmanager::parse_alerts`, `kubernetes::restart_path`, `probe::health_for_status`, `dns::encode_query`, `http::client`, `Service`, `screens::overview`, `routes::catalog` and `router`.
- [ADR 5](docs/adr/0005-installable-app-and-service-worker.md): the service worker of the installable app is the one exception to "no script" in ADR 2.
- A design system for the web interface: colours, type, space, radius and shadows as CSS custom properties; a light and a dark theme that follow the device, with a choice kept per browser (`/theme/{auto|light|dark}`); the paapeOS mark (`/assets/icon.svg`) as logo and favicon; system fonts; a line icon for every module, drawn inline as SVG with no external dependency.
- A responsive layout: a side rail of modules on wide screens; on phones a top bar, a bottom tab bar (Overview, Apps, Infrastructure, Monitoring and "More", a sheet with every other module, the preferences and the account) and touch targets of at least 44 px. Tables become one card per row below 640 px, each value labelled with its column.
- The interface installs as an app on Android and other platforms: `/manifest.webmanifest` (name, icons of 192 and 512 px, a maskable icon, shortcuts, theme colour), an Apple touch icon, `theme-color` for each theme, and a minimal service worker (`/sw.js`) that keeps only the offline page (`/offline`), the stylesheet and the icons, never data ([ADR 5](docs/adr/0005-installable-app-and-service-worker.md)).
- Pages for every state: a loading page when the data takes longer than `[server] deadline_seconds` (3), which asks again in 2 s while the load goes on in the background; a 404 page of its own (and `{"error": "not_found"}` for clients); a sign-in page on its own card; icons and clear titles for empty, not configured and failed sections.
- A restart asks for confirmation first, in a panel that says what is restarted and that the action is audited, without script.
- The automatic refresh can be turned off per browser (`/refresh/{on|off}`, and a link at the foot of every page), and is off for browsers that report a preference for reduced motion (the `Sec-CH-Prefers-Reduced-Motion` client hint, asked for with `Accept-CH`).
- `Cell::Trend`, a screen cell with values over time (from 0 to 1, oldest first) and a label in words. The service map has a "Last checks" column with the latest 60 health samples of each service when health history is kept (`Service::trends`), drawn as a sparkline on the web and as block characters (`▁▅█`) in the terminal.
- CI tests and builds `paapeos-client` and `paapeos-cli` on macOS and Windows, and keeps the `paapeos` binaries as artifacts.
- `paapeos`, a command line and terminal interface for Linux, macOS and Windows (crate `paapeos-cli`, [docs/reference/cli.md](docs/reference/cli.md)). A command for every route of the server: `status`, `apps`, `infra`, `storage`, `monitoring`, `media`, `code`, `ml`, `vault`, `agents`, `dns`, `services`, `inventory`, `adapters`, `context`, `alerts`, `audit`, `history <service>`, `whoami`, `routes`, `version`, `ping`, `restart <ns>/<kind>/<name>` (asks first, `--yes` to skip; audited by the server), `call [tool] [json]` (a bridge to the MCP tools), `login`/`logout`, `ui <module>`, `tui` and `completions bash|zsh|fish|powershell`. Module commands draw the module's screen as text; `--json` prints the server's JSON as sent. Options come from flags, `PAAPEOS_*` variables and a user configuration file (`~/.config/paapeos/config.toml` and its macOS and Windows equivalents), with the token given directly, in a file or by a command (for password managers); `login` checks the token and writes the file with mode 600 on Unix. `--lang en|es|pt`, `--no-color`, `NO_COLOR` and `TERM=dumb` are honoured, and exit codes tell errors apart.
- A text renderer for `ui::Screen`: aligned tables measured with `unicode-width`, bars for meters, and a symbol with every state (`●` `▲` `✖` `○`), so colour is never the only sign. Control characters and bidirectional overrides from providers are shown escaped.
- `paapeos tui`: an interactive interface on ratatui 0.30 and crossterm with the Charm palette of `ratatui-bubbletea-theme`. Header with the server, the caller and the time since the last load; a sidebar of modules (tabs below 96 columns); the screen's blocks; a footer of keys; a minimum size message. Loads in the background without blocking keys and refreshes on an interval. Keys `q`/`Esc`/`Ctrl-C`, `↑↓`/`j k`, `Tab`/`Shift-Tab`, `Enter`, `r`/`R`, `/` (filter), `?` (help) and `y` (copies the equivalent command over OSC 52); a restart needs a yes in a dialog; optional mouse. It refuses to start without a terminal or with `TERM=dumb`. Contract in [docs/explanation/tui-design.md](docs/explanation/tui-design.md).
- [docs/reference/cli-tui-parity.md](docs/reference/cli-tui-parity.md) maps every route of the catalog to its command and its place in the terminal interface; tests fail when a route has no command, a command named there does not exist, or a document leaves one out.
- Interface texts of the command line and the terminal interface in `locales/{en,es,pt}.toml` (`cli.*`, `tui.*`).
- `paapeos-client`: a typed, documented HTTP client for the JSON API and the MCP endpoint. It reads answers into the server's own types, sends the API token as `Authorization: Bearer`, has a time limit, uses rustls with an optional extra CA bundle, never follows a redirect, and reports `ClientError` variants (`Unauthorized`, `Forbidden`, `NotFound`, `Timeout`, `Unreachable`, `Decode`, `Mcp`...). Tests run it against the real router with fake providers on a loopback port.
- The aggregates of the JSON API (`Overview`, `Attention`, `AttentionKind`, `Infra`, `Storage`, `Network`, `Monitoring`, `Media`, `Code`, `MachineLearning`, `Vault`, `Snapshot`...) implement `Deserialize`, so a Rust client reads the JSON API into them. They are defined in `paapeos_core::api` (and re-exported by `paapeos-app` under their old paths), so `paapeos-client` depends on `paapeos-core` alone, without the use cases or tokio, and they follow the stability policy of ADR 3.
- `ProviderError` has the variants `Timeout`, `Unauthorized`, `NotFound` and `Unsupported`, besides `Unreachable` and `Invalid`, with `kind()`, `message()` and `is_transient()`. HTTP 401/403 become `Unauthorized`, 404 `NotFound`, timeouts `Timeout`.
- Every model, service-registry and screen type of `paapeos-core` (`Section`, `Machine`, `Screen`, `Block`, `Card`...) implements `Deserialize` as well as `Serialize`, so a Rust client reads the JSON API into the same types. Tests check that every screen survives a JSON round trip.
- Write and state ports for the next release, as documented interfaces with no implementation yet: `WorkloadControl::restart`, `StateStore` (get, put, delete, keys) and `AuditLog` (record, recent), with the model types `WorkloadRef` and `AuditEvent`.
- `paapeos_core::async_trait` re-exports the attribute the port traits use.
- `[workspace.lints]`: `missing_docs` is denied, `unsafe_code` forbidden, and broken intra-doc links, bare URLs, invalid HTML and code-block attributes and missing crate docs are errors for rustdoc; clippy denies missing `# Errors` and `# Panics` sections. Every public item of `paapeos-core` is documented, with doc-tests for the main types and every port; the other crates allow missing docs until they are documented.
- CI builds the documentation with warnings as errors, and checks the workspace on the minimum supported Rust.
- `paapeos-store`, the internal database: an audit log, the health history of every service and small key-value state, on one [redb](https://www.redb.org) file (`[state] path`) or in memory when no path is set. `[state] history_days` (7) and `sample_seconds` (60) set how much history is kept and how often it is sampled.
- Domain types for access and actions: `Role` (`viewer`, `operator`), `Principal`, `WorkloadKind` (`Deployment`, `StatefulSet`, `DaemonSet`), `HealthSample`, `AuditOutcome::Requested`, `WorkloadRef::is_cluster_name`, and `model::time` for RFC 3339 timestamps.
- The `HealthHistory` port, and `Providers::control` for the `WorkloadControl` port.
- `[actions] restart_namespaces`: the namespaces whose workloads an operator may restart. Empty by default, which keeps restarting off.
- `Cell::Command`, a screen cell that asks for an action (`Command::RestartWorkload`).
- The Kubernetes adapter restarts Deployments, StatefulSets and DaemonSets the way `kubectl rollout restart` does: it patches the pod template's `kubectl.kubernetes.io/restartedAt` annotation. It needs the `patch` verb in the allowed namespaces.
- `Service::restart` audits every restart: a refusal (not an operator, a namespace that is not allowed, an invalid name, nothing that can restart) as one event; an attempt as a `requested` event written before anything changes, then its result. An action that cannot be recorded is not carried out. `Service::audit` lists the log.
- `Service::sample_health` stores the health of every service once per cycle and prunes what is older than the retention; `Service::history` reads it back.
- The Infra screen has a restart button on each workload the caller may restart: only for an operator, and only in an allowed namespace.
- Sign-in and access control (`[auth]`, [ADR 4](docs/adr/0004-actions-with-tokens-and-audit.md)): API tokens with a name and a role (`viewer` or `operator`), declared as SHA-256 hashes or read from a `token_file`, sent as `Authorization: Bearer`, compared in constant time. `mode = "open"` (the default) keeps reading open, with a warning in the log and on every page; `mode = "token"` requires a token or a session everywhere but `/healthz`, the stylesheet, `/api/v1/version` and `/login`.
- Browser sessions: `/login` exchanges a token for an `HttpOnly`, `Secure`, `SameSite=Strict` cookie; `/logout` and every action form carry a per-session CSRF token and are refused from another origin. The navigation shows who is signed in.
- `paaped token new --name X --role operator` prints a new token once and the `[[auth.tokens]]` entry with its hash; `paaped token hash` hashes a token read from standard input.
- `POST /api/v1/actions/restart` (`{namespace, kind, name}`), the `restart_workload` MCP tool (annotated destructive; bearer tokens only) and a restart button on the Infra page, all through the audited use case.
- `GET /api/v1/whoami`, `GET /api/v1/audit` and `GET /api/v1/history/{service}`. The route catalog lists each route's `access` (`public`, `read`, `act`).
- paaped samples the health of every service in the background and opens the state store at start, warning when it is kept in memory.
- The API reference documents authentication and actions; the deployment guides cover persistent state, tokens in Secrets and the Role that allows restarts; a threat model (now in `docs/explanation/security.md`).
- The Kubernetes adapter lists DaemonSets among the workloads (ready and desired nodes), and reads CronJobs and Jobs, PersistentVolumeClaims of every storage class, Services of type `LoadBalancer` and Ingresses. New model types `ScheduledJob`, `FailedJob`, `Jobs`, `VolumeClaim`, `LoadBalancer`, `IngressRoute`, `Pool` and `Disk`, each with a `health()`.
- `ClusterProvider::{jobs, claims, load_balancers, ingresses}` and `MachineProvider::{pools, disks}`, with default implementations that answer `Unsupported`, which a screen shows as not configured.
- Infra shows the scheduled jobs (schedule, last run, last success, suspended, running) and the failed runs not followed by a success; Storage shows storage pools, disks and storage claims; Network shows load balancer addresses and ingress routes. These blocks only appear when there is something to show or their source failed.
- The overview needs attention for a scheduled job whose latest run failed, a failed run no scheduled job stands for, a storage pool that is not online and a disk that is failing or wearing (attention kinds `job` and `storage`).
- The Prometheus adapter reports storage pools from `node_zfs_zpool_state` (`node_exporter`) or `zfs_pool_health` and its size metrics (`zfs_exporter`), and disks from `smartctl_exporter` (`smartctl_device*`) or the `smartmon` text-file collector: model, capacity, SMART result, temperature, reallocated and pending sectors, hours powered on. Without those metrics the lists are empty and the blocks do not appear.
- Media managers, each optional as a `[[services]]` entry: `sonarr` and `radarr` (download queue and missing items, API v3 with `X-Api-Key`), `qbittorrent` (total speeds and active torrents, Web API v2, with an optional login by `options.username` and a password file) and `seerr` (requests waiting for approval in Overseerr, Jellyseerr or Seerr, with their titles). New capabilities `downloads`, `wanted` and `requests`, ports `DownloadProvider`, `WantedProvider` and `RequestProvider`, and model types `Download`, `Downloads`, `Transfer`, `WantedItem`, `Wanted`, `MediaRequest` and `Requests`. The Media screen shows one block per source.
- Parsing of every new adapter is tested against JSON fixtures in `crates/paapeos-providers/tests/fixtures/`, and a test checks that each adapter delivers only the capabilities it declares.
- The adapter reference (`docs/reference/adapters.md`): every adapter with its capabilities, whether it needs a `url` and a `token_file`, its options and defaults, the endpoints it calls, paging limits and the Kubernetes resources it reads.
- The context for agents lists scheduled jobs, pools, disks, storage claims, load balancer addresses, downloads, missing items and pending requests.
- `deploy/kubernetes/paapeos.yaml` grants `list` on daemonsets, cronjobs, jobs, persistentvolumeclaims and services, and documents what each resource is read for and the per-namespace `patch` a restart needs.
- `OptionError` and `I18nError` replace `String` errors in `ServiceEntry::{string, boolean, strings}` and `I18n::load`.

### Changed

- The release workflow runs the CI checks (it calls `ci.yml`) before it builds anything, and refuses a tag whose version has no section in `CHANGELOG.md`. The release notes are that section, followed by the image digest; jobs build, push, sign and publish separately, each with only the permissions it needs, and `cross` is pinned to 0.2.5.
- The offline image archives (`paapeos-image-<version>-<arch>.tar`, same names as before) are copied from the image that was pushed and signed instead of being built a second time.
- The workspace crates are marked `publish = false`: they are built from this repository, not published to crates.io.
- Every GitHub Action is pinned by its full commit SHA with the version in a comment. Workflows have no permissions by default, each job asks only for what it needs, and checkouts keep no credentials.
- CI runs doc-tests as a step of their own, checks the minimum Rust read from `rust-version` in `Cargo.toml` (so the two cannot drift apart), and builds and tests the `paapeos` command on Linux as well as macOS and Windows. `.github/actions/setup-rust` installs the pinned toolchain in every job.
- CI and releases build with the Rust pinned in `rust-toolchain.toml` (1.100.1) instead of whatever stable is current, and the container image starts from `distroless/static-debian12:nonroot` pinned by digest, so a tag builds the same way on any day. Raising either is a commit of its own.
- The documents in `docs/` moved to `tutorials/`, `how-to/`, `reference/` and `explanation/`; old paths in code comments and messages follow them. Contradictions are gone: the version is no longer called 0.1, Plex is listed as shipped rather than planned, the module layout and the number of clients agree everywhere, and the content security policy is described as it is (scripts only from the server itself, for the service worker).
- The READMEs in English, Spanish and Portuguese have the same sections, including documentation and status.
- `SECURITY.md` names the supported versions and the reporting channel: GitHub Security Advisories (private vulnerability reporting) on the repository.
- `missing_docs`, `clippy::missing_errors_doc` and `clippy::missing_panics_doc` are denied in every crate; the temporary allowances in `paapeos-app`, `paapeos-providers`, `paapeos-web` and `paaped` are gone, and every public item has a summary, details and an `# Errors` section where it returns a `Result`.
- The content security policy no longer allows inline styles (`'unsafe-inline'` is gone): bars and sparklines are SVG with attributes, poster colours are one of 24 classes. It names `script-src 'self'`, `object-src 'none'`, `img-src`, `worker-src` and `manifest-src`.
- `/assets/app.css` is now one of the files served by `/assets/{file}`, kept for a day and asked for with the version.
- Meters show the value once for screen readers (the bar is hidden from them) and write the band (`elevated`, `high`) next to the value, so colour is never the only sign.
- The context for agents reads the notes file without blocking the server's threads.
- Every module's data is reused for a short while (10 s for overview, infra, storage, network and monitoring; 30 s for media, code, models and the vault), so pages, the JSON API, the context for agents and the MCP tools share one load instead of asking every provider on each request. While a load runs, other readers get the previous value (stale while revalidate) instead of waiting; a successful restart clears the infra and overview data.
- Probes of apps, agents and services and DNS lookups run at most 16 at a time.
- `screens::services` takes the health samples of each service as a third argument.
- `AppState::service` is an `Arc<Service>`, and `AppState` holds the `Auth` built from `[auth]`.
- The MCP server's instructions and the API reference no longer call paapeOS read-only. ADR 1 (read-only first) is superseded by ADR 4.

- `paapeos-core` is split into the domain (`model`, `ports`, `service`, `section`, `config`) and `presentation` (`ui`, `i18n`, `format`), with a one-way boundary ([ADR 3](docs/adr/0003-core-as-a-stable-api.md)). `paapeos_core::ui` is now `paapeos_core::presentation::ui`, and so on.
- Translation keys left the domain enums: `Health` and `Module` get theirs from the `presentation::i18n::TextKey` trait.
- Web and HTTP concerns left the core: page paths are in `paapeos_web::routes::page_path`, the `Accept-Language` parser is in `paapeos-web`, `[server]` is read by `paapeos_web::ServerSettings` and `[http]` by `paapeos_providers::http::HttpSettings`. The configuration file keeps the same keys.
- Sizes in bytes are `u64` everywhere in the model (`Machine`, `Filesystem`, `Volume`); the JSON API sends them as integers. `format::bytes` takes a `u64`.
- `AdapterInfo` holds owned strings instead of `&'static str`, so it can be deserialized.
- A card that leads to another module carries `Card::module` instead of a hard-coded path.
- Public enums that are expected to grow are `#[non_exhaustive]`: the error types, `Block`, `Cell`, `CardStyle`, `Tone`, `Capability`, `AppSource` and `Lang`.
- The minimum supported Rust (`rust-version`) is 1.90, what the locked dependencies (redb 5) require; it was wrongly 1.80.
- `WorkloadControl::restart` takes the workload's kind as well as its namespace and name.
- `config.example.toml` and `deploy/kubernetes/config.toml` declare every service as `[[services]]`.

### Fixed

- Any signed-in caller, a viewer too, could empty the in-memory audit log (the default without `[state] path`) by sending about 10 000 restart requests, each refused and recorded, or grow the redb file without end. Actions are now limited per caller (`ActionLimit`, 10 attempts a minute, refusals included): beyond it `Service::restart` returns `ActionError::TooMany`, the API answers 429 with `Retry-After`, and only the first attempt over the limit is recorded. The in-memory log drops the oldest refusal before any requested, succeeded or failed event. `NotAudited` became `ActionError::NotAudited`. The retention of the file log is documented.
- The kind of a provider's error was lost at the edge of the use cases: a failed section held only text. `Section::Failed` now carries a `Failure` (`kind`, `message`), and the JSON of a failed section gains a `kind` field (`timeout`, `unauthorized`, `not_found`, `unreachable`, `invalid`, `unsupported`, `other`) next to `data`, which keeps the message, so existing clients read it as before. `FailureKind::is_transient` tells what may pass if asked again.
- A client built against an older core failed the whole answer when a newer server sent a kind it did not know: `#[non_exhaustive]` only helps at compile time. `Block`, `Cell`, `Command`, `CardStyle`, `Tone`, `Capability`, `TokenUse`, `AppSource`, `AuditOutcome`, `WorkloadKind` and `Role` now read an unknown value as `Unknown`, and `AttentionKind` (now `#[non_exhaustive]`) as `Other`, so the rest of the screen or answer still reads. `Role::Unknown` may do nothing and is refused in `[auth]`; the restart use case refuses `WorkloadKind::Unknown`. ADR 3 states the rule, and a test reads a screen with blocks, cells, tones, styles and commands it does not know.
- The release verification guide used one `OWNER` for the certificate identity, which keeps the repository's exact case, and for the image name, which is lower-case: it now sets `REPO` and `IMAGE` apart.
- On phones, the restart confirmation opens inside the row's card instead of past the screen's edge, error details scroll inside their box, and the danger button keeps AA contrast in the dark theme; the footer's grey text is AA on the light background.
- The deployment files ran the previous image with a configuration it refuses: `deploy/kubernetes/paapeos.yaml`, `deploy/compose/compose.yaml` and the image archive in the offline install guide now name 0.9.0, and a test fails when any of them names another version than the crate.
- The Kubernetes deployment updates with `strategy: Recreate` instead of a rolling update. With `[state] path` on a volume, a surge pod waited for the old pod's lock on the state file (and for a ReadWriteOnce attachment) while the old pod waited for it, so the rollout never finished. A test keeps it that way.

- `nosniff`, `no-store`, `Referrer-Policy` and the content security policy are set on every answer (JSON, Markdown, errors), not only on pages; files of the interface keep their own cache rule.
- An `Authorization` header with a scheme other than `Bearer` (HTTP Basic from a reverse proxy, say) answered 401 on every route, `/healthz` and open mode included. Other schemes are now ignored, and `Bearer` is matched without regard to case.
- Preference cookies (language, theme, refresh) are not `Secure`: they hold no secret, and browsers drop a `Secure` cookie set over plain `http://`, so the choices did not stick on a server reached over HTTP on a LAN.
- An unknown address answered 404 with an empty body; it now gets a page with the navigation, or JSON under `/api/` and for clients that ask for JSON.
- Counts are written in the singular or the plural (`1 title`, `12 titles`) through `I18n::count`, which reads `key.one` and `key.other`; the media screen no longer says "1 títulos".
- Library kinds (`movie`, `show`, `artist`, `photo`), playback states and alert severities reported by providers are translated through `I18n::known`, which keeps any code it does not know as it came. The signed-in role is translated too.
- The language switch no longer follows a `Referer` whose path starts with `/\`, which browsers treat as another host.

- `format::percent` shows `–` for `NaN` instead of `NaN%`, and the Prometheus adapter treats `NaN` and infinite samples as missing values.
- The shared HTTP client follows a redirect only to the same host and never from `https` to `http`, so a token in a custom header (`X-Plex-Token`) is not sent to another host. A redirect that is not followed is an `Invalid` error that says so.
- `token_file` is no longer ignored in silence: each adapter declares whether it reads one (`AdapterInfo::token`, `TokenUse`), a service whose adapter sends no token (`vaultwarden`, `web`) is refused, and Prometheus, Alertmanager and Gatus send it as a bearer token.
- A response without the list an API should return (`data`, `items`, `MediaContainer`) is an `Invalid` error instead of an empty list, in the Forgejo, OpenAI-compatible, hub, Hangar, Plex and Kubernetes adapters.
- Lists are paged: Kubernetes follows `continue` (500 per page), Forgejo pages up to `X-Total-Count`, the hub follows its `Link` header only on its own host, and Hangar follows `next_cursor` or `offset`. Each stops at a fixed number of pages.
- The `hf-hub` adapter without a `url` (huggingface.co) needs `options.author`, instead of listing a thousand public models.
- The app prober counts 404, 410 and 421 as degraded, not up.
- The DNS client uses a random query id, rejects packets that are not responses (QR bit), and asks again over TCP when the UDP answer is truncated (TC bit).
- Token files are read through one helper in every adapter.

### Deprecated

- The `[providers]` section of the configuration file. It still works: `paapeos_providers::legacy` turns each block into the equivalent `[[services]]` entry and `paaped` logs a warning.

## [0.8.0] - 2026-12-14

### Added

- The `hangar` adapter: reads a Hangar model hub through its own API, so the machine learning screen tells what is really stored from what is only listed.
- `[[inventory]]`: the machines and devices as the owner declares them (address, role, system, hardware, access, what runs there, notes), served at `/api/v1/inventory`, as the MCP tool `inventory` and as a section of the context for agents.

## [0.7.0] - 2026-12-14

### Added

- `GET /api/v1/ui/{module}`: any module's screen as generic, translated blocks, for any front end.

### Changed

- The kernel builds all twelve screens as blocks (`paapeos_app::screens`). The web layer keeps one renderer (`render.rs`) and no module-specific view.

### Fixed

- The kind of a provider's error was lost at the edge of the use cases: a failed section held only text. `Section::Failed` now carries a `Failure` (`kind`, `message`), and the JSON of a failed section gains a `kind` field (`timeout`, `unauthorized`, `not_found`, `unreachable`, `invalid`, `unsupported`, `other`) next to `data`, which keeps the message, so existing clients read it as before. `FailureKind::is_transient` tells what may pass if asked again.
- A test that assumed the order of modules.

## [0.6.0] - 2026-12-14

### Added

- The service registry: every service is declared once as a `[[services]]` entry with an `adapter`, and every adapter is one row of one table (`paapeos_providers::registry::ADAPTERS`).
- The Services screen, `/api/v1/services`, `/api/v1/adapters`, `paaped --adapters` and the MCP tools `services` and `adapters`: the map of what runs and what feeds each screen.
- The screen contract: screens as generic blocks any front end can draw, starting with the Services screen.
- The `hf-hub` adapter, for any hub that speaks the Hugging Face Hub API.

### Changed

- The screen renderer lives in its own file of `paapeos-web`.

## [0.5.0] - 2026-12-14

### Added

- The route catalog: every route is declared once, with its kind and summary; the router, `/api/v1/routes` and the context for agents are built from it.
- `POST /mcp`: a Model Context Protocol server that offers every module as a read-only tool.

### Changed

- `paapeos-web` is organized as one controller function per route.

## [0.4.0] - 2026-12-14

### Added

- `GET /api/v1/context` (and `/context.md`): one Markdown document for AI agents, with the owner's notes (`[context] notes_file`) and then the live state of every module.

## [0.3.0] - 2026-12-14

### Added

- The Media module, with the Plex adapter: libraries with their size and what is playing.
- The Code module, with the Forgejo adapter (Forgejo and Gitea): repositories, most recently updated first.

## [0.2.0] - 2026-12-13

### Added

- The Agents module: each AI agent declared in `[[agents]]`, with the workload that runs it and whether its address answers.
- The Network module: every configured DNS server is asked for every app host and listed name, and a name that a server does not know needs attention.
- CI runs on every branch, and lints and tests even when the format check fails.

## [0.1.1] - 2026-12-13

### Fixed

- The kind of a provider's error was lost at the edge of the use cases: a failed section held only text. `Section::Failed` now carries a `Failure` (`kind`, `message`), and the JSON of a failed section gains a `kind` field (`timeout`, `unauthorized`, `not_found`, `unreachable`, `invalid`, `unsupported`, `other`) next to `data`, which keeps the message, so existing clients read it as before. `FailureKind::is_transient` tells what may pass if asked again.
- Apps are never probed more than once every 15 seconds, and paapeOS answers a probe of itself without rendering a page: listed among its own apps, each probe rendered a page that probed again.

## [0.1.0] - 2026-12-13

### Added

- paapeOS, a read-only control panel for a homelab: one static Rust binary (`paaped`) that reads the tools already running and shows one picture, with nothing made up. A module whose provider is missing says "not configured"; one whose provider fails shows the error.
- Modules Overview, Apps, Infrastructure, Storage, Monitoring, Machine learning and Vault, each a server-rendered page and a JSON endpoint under `/api/v1/`.
- Providers for Prometheus (`node_exporter`), Alertmanager, Gatus, Kubernetes (nodes, workloads, Ingress hosts as apps), Longhorn, Vaultwarden, OpenAI-compatible model servers and Hugging Face.
- One configuration file; every provider optional; unknown keys are errors; `paaped --check`.
- English, Spanish and Portuguese, chosen from the browser or with one click.
- Deployment files for Kubernetes (a read-only role), Docker Compose and systemd; a release workflow that builds static amd64 and arm64 binaries and a multi-architecture image.
- ADR 1 (read-only first) and ADR 2 (server-rendered HTML).

### Fixed

- The kind of a provider's error was lost at the edge of the use cases: a failed section held only text. `Section::Failed` now carries a `Failure` (`kind`, `message`), and the JSON of a failed section gains a `kind` field (`timeout`, `unauthorized`, `not_found`, `unreachable`, `invalid`, `unsupported`, `other`) next to `data`, which keeps the message, so existing clients read it as before. `FailureKind::is_transient` tells what may pass if asked again.
- ZFS pools are counted once, with the space of their datasets; app titles; texts that read well in the singular and the plural.

[Unreleased]: https://github.com/Mpaape/paapeos/compare/v0.9.1...HEAD
[0.10.0]: https://github.com/Mpaape/paapeos/compare/v0.9.1...HEAD
[0.9.1]: https://github.com/Mpaape/paapeos/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/Mpaape/paapeos/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/Mpaape/paapeos/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/Mpaape/paapeos/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/Mpaape/paapeos/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/Mpaape/paapeos/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/Mpaape/paapeos/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/Mpaape/paapeos/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/Mpaape/paapeos/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/Mpaape/paapeos/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/Mpaape/paapeos/releases/tag/v0.1.0
