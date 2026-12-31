# Working on paapeOS (for AI agents and new contributors)

Read this first. It holds the premises every change must respect, where things
live, and the checks a change must pass. Human contributors: the same rules
apply; see also [CONTRIBUTING.md](CONTRIBUTING.md).

## Premises (not negotiable)

1. **Rust, always.** The kernel, adapters, clients, CLI, TUI and any helper
   that ships with paapeOS are Rust. No shell or Python glue in the product.
2. **Agnostic.** paapeOS runs on anyone's homelab. Kubernetes, Docker, Plex,
   Forgejo and every other product are *means*, reached through adapters; the
   core (`paapeos-core`) never names a product or a transport.
   The operating system is a means too: **paapeOS is a layer, in Rust, over
   whatever system a machine already runs.** It is delivered as binaries for
   Linux of any distribution (static), macOS and Windows. No feature may need
   one distribution, package manager or service manager: what differs between
   systems lives in an adapter, and a system without it says so instead of
   failing. A package for one distribution is only a wrapping of the same
   binaries: it adds convenience, never a feature. The terminal is a
   first-class interface, for machines that have no graphical one.
3. **Built like an operating system, inside out.** Kernel and API first, then
   users and permissions, audit, drivers (adapters), the app/package model,
   the event bus, and only then the visual shell. The shell draws what the
   API exposes and holds no logic of its own.
4. **A pool of machines, tasks placed by a scheduler.** Machines of any kind
   (architecture, OS, CPU, RAM, GPU) can join the pool easily. Work is never
   pinned to a machine by hand: a task declares what it needs, machines
   announce capacity and live load, and the scheduler chooses.
5. **Nothing private in this repository.** It is public. No real IP
   addresses, host names, domains, people, e-mail or secrets. Examples use
   documentation ranges (`192.0.2.0/24`) and `example.org`. Site-specific
   configuration and credentials live with the operator (their own git
   server and secret vault), never here.
6. **Nothing mocked.** Every screen shows real data from a real adapter, or
   says plainly that a module is not configured.

## Where things are

| Path | What |
|---|---|
| `crates/paapeos-core` | domain types, ports (traits), presentation blocks; no I/O |
| `crates/paapeos-store` | internal database (redb): users, tokens, audit, history |
| `crates/paapeos-app` | use cases; composes ports |
| `crates/paapeos-providers` | adapters to real services |
| `crates/paapeos-provenance` | the offline check of a release's signature (ADR 43), for the server and the agent; with the feature `download`, a release's files once it holds |
| `crates/paapeos-web` | HTTP API, MCP, web UI; route catalog is the single source |
| `crates/paapeos-client` | Rust client for the API |
| `crates/paapeos-cli` | `paapeos` command line and terminal UI |
| `crates/paapeos-app-sdk` | the app SDK: write an app in Rust, outside this repository (public contract, ADR 21) |
| `crates/paapeos-docs` | `docs/reference` compiled into the binaries, for `/api/v1/docs`, MCP resources and `paapeos docs` |
| `crates/paapeos-agent` | `paapeos-agent`, the machine agent: joins a machine to the pool and runs its tasks (Linux, macOS, Windows) |
| `crates/paapeos-probe` | where a machine stands on its network and how long echoes take (ADR 94), for the agent and the server; what the times mean is decided in `paapeos_core::detect` |
| `crates/paapeos-release` | `paapeos-release`, run by the release workflow and never shipped: the winget manifest and the Homebrew formulas from a release's sums (ADR 43), the update index (ADR 59) and the television's module file |
| `crates/paapeos-service` | installs the two binaries as services of any system: a pure plan per system (systemd, OpenRC, launchd, Windows) and an executor that undoes a failed run |
| `crates/paapeos-tv` | the television client (ADR 38, ADR 45): rules of focus and navigation in plain Rust, and a half compiled only for `wasm32-unknown-unknown`; `app/` holds its page, manifest and style, `art/` the drawings of its icons, `android/` the Android TV host and manifest |
| `crates/paapeos-desktop` | the desktop client (ADR 42): the shell in a window of the system's webview, sign-in by approval, the credential in the system's vault; the rules build anywhere, the window behind the `window` feature |
| `crates/paaped` | the server binary; its `tests/` hold the end-to-end tests (a real server and real agents) |
| `deploy/install` | the two entry scripts of the one-line installers (`install.sh`, `install.ps1`), served filled in by the server (ADR 43); the only product code that is not Rust |
| `examples/` | example apps (`apps/bookmarks`, a workspace of its own on the SDK) and widgets (`widgets/rss-reader`, compiled with the guide it comes from) |
| `docs/` | Diátaxis: tutorials, how-to, reference, explanation, ADRs |
| `docs/roadmap.md` | what comes next and in which order |

To add a widget or app, start with
[docs/how-to/build-a-native-widget.md](docs/how-to/build-a-native-widget.md)
and [docs/explanation/widgets-and-apps.md](docs/explanation/widgets-and-apps.md).
A design decision gets an ADR in `docs/adr/` (copy `template.md`).

## Commit every step

- Each step that compiles is a small commit, made right away: the types, then
  the port, then the store, the route, the screen, the tests. Never one large
  commit at the end.
- Never leave work only on disk. Do not go more than about twenty minutes
  without a commit. If you must stop while a step does not compile yet,
  commit it anyway as `wip(<scope>): ...` and say so in the message.
- If you find uncommitted work when you start, review it and commit it before
  anything else.
- At the end, tidy the history of your own commits (`git commit --fixup`, then
  `GIT_SEQUENCE_EDITOR=: git rebase -i --autosquash <base>`) so it reads well,
  without dropping anything. Only rewrite commits that have not been pushed:
  check with `git fetch` and `git log origin/<branch>` first, and never rewrite
  what is already there.
- Stage only your own paths (`git add <paths>`), never `git add -A` or
  `git commit -a`, when someone else may be working in the same tree.
- Only people may be credited as authors, committers or signers. Never
  attribute work to a model or tool in Git identity fields, commit messages,
  signatures or trailers, including `Co-Authored-By` and `Signed-off-by`.
  Omit generation credits, session links and tool references from commits,
  pull requests and comments. This rule overrides attribution defaults.
  Check the author, committer and full message before pushing.

## Before you push

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
```

All four must pass locally; CI runs the same and more (cargo-deny, the three
operating systems). Update the docs in the same change.

## The changelog is how releases are planned

Every change has its entry in `CHANGELOG.md`, under `[Unreleased]`, in the
same pull request: what changed for people, in the right group (Added,
Changed, Deprecated, Removed, Fixed, Security), with `**Breaking:**` first
when something must be done to upgrade. What `[Unreleased]` holds is what
the next release is decided and written from, so an entry never describes
work that is not in the branch. A check refuses a pull request without one;
the label `no-changelog` is for a change nobody who uses or builds on
paapeOS would notice. After merging `main`, look at the section again: a
merge can leave an entry under the wrong group.

## How work reaches main (GitHub Flow)

1. `main` is always releasable. Nobody pushes to it; it only moves by
   merging a pull request whose checks are green.
2. One short-lived branch per change, cut from the latest `main`:
   `feat/<topic>`, `fix/<topic>`, `docs/<topic>`, `chore/<topic>`.
   **A branch on the server is how others know the work is taken.** Before
   you start, `git fetch --prune`, then `git branch -r` and `gh pr list`:
   if the topic is there, join that branch or pick something else. Push
   yours with its first commit, even an empty one that says what it is for.
3. Commit every step that builds. Never leave work only on disk. Tidy the
   history before the pull request, without rewriting commits already pushed.
4. Push after every commit, finished or not, and before you stop: work that
   is only on one computer is invisible and can be lost. CI runs on pull
   requests and on `main`; a bare branch push runs nothing, so half-done
   work does not paint the project red. Open the pull request when the four
   commands above pass.
5. Merge when CI is green, then delete the branch. Small pull requests are
   squashed; a long feature branch keeps its commits with a merge commit.
6. Merge each finished piece as soon as it is green, behind a setting that
   is off by default if it is not ready for users. Do not pile finished
   work on a branch waiting for a release.
7. A release is a tag `vX.Y.Z` on `main`; the release workflow does the rest.

## In place since 0.10, and what comes next

1. Machine pool and enrolment, task scheduler and runner adapters: in
   place (the agent, the Kubernetes Job runner, the API, the CLI, the web
   pages). See
   [docs/explanation/pool-and-scheduler.md](docs/explanation/pool-and-scheduler.md);
   the contract is ADR 9 and ADR 10, and its acceptance tests are in
   `crates/paaped/tests/pool_*.rs`. Weakening one of them to make a change
   pass is not allowed.
2. Identity: single sign-on. paapeOS is an OpenID Connect relying party for
   people (any standards-compliant provider; none is assumed) and keeps
   tokens for machines and agents. Roles come from provider groups. The
   apps it lists should sign in through the same provider, so nobody
   re-authenticates per app. Nothing downstream may invent its own login.
3. App and section manifests, per-app permissions, event bus: in place
   (sections as data, the manifest contract, install and the app protocol,
   grants, the event bus and the notification centre). See
   [docs/reference/app-manifest.md](docs/reference/app-manifest.md) and
   ADR 13 to 16; the hostile-app end-to-end test is
   `crates/paaped/tests/apps_end_to_end.rs`.
4. Communications: one outbound port with channel adapters (SMTP e-mail,
   push, webhook, the in-app notification centre). A message has a kind
   (alert, notice, transactional, digest) and policy routes kinds to
   channels; apps publish events and never talk to a mail server or a push
   service themselves. Delivery is recorded and retried. In place: see
   [ADR 18](docs/adr/0018-communications.md); its crash-point tests are in
   `crates/paapeos-app/src/comms/tests.rs` and
   `crates/paaped/tests/comms_end_to_end.rs`.
5. The visual shell (desktop and phone), drawn from the API: in place,
   behind `[server] shell` (ADR 27). It holds no rule about the lab.
6. Sections of people and the household: finance, health, reading, news
   (ADR 25), the smart home, messages, games, study (ADR 26) and the Studio
   (ADR 29): in place, each behind a neutral port. Who may read one is
   decided in the use case, never in a front end.
7. Projects ([ADR 37](docs/adr/0037-projects.md)): milestones, issues, pull
   requests with their checks and releases, read from the code host
   behind a neutral port. paapeOS keeps no tasks, and what was not read is
   never shown as done; `crates/paapeos-core/src/projects/tests.rs` holds
   that rule.

What comes next, in order, is in [docs/roadmap.md](docs/roadmap.md#next).

## Visual design reference

The Cyberpunk portal and compact television client have a maintained visual
baseline in [docs/design/reference](docs/design/reference/README.md).
Consult the screenshots before changing layout, artwork, typography or
navigation. Preserve the established design when extending functionality.
Changes that replace the visual direction or main navigation require the
owner's explicit direction. Compare affected screens in review and retain
the reference until the owner accepts a replacement.
