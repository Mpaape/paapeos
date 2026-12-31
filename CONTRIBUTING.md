# Contributing

Thank you for helping. This page says how to build paapeOS, what a change
needs before it is merged, and how commits and releases are written. By
taking part you agree to the [code of conduct](CODE_OF_CONDUCT.md). Report
vulnerabilities privately, as [SECURITY.md](SECURITY.md) explains, never in an
issue.

## Build and run

You need [rustup](https://rustup.rs). `rust-toolchain.toml` pins the Rust
that CI and releases use, and rustup installs it on the first `cargo`
command. paapeOS also builds on Rust `1.90` (the `rust-version` in
`Cargo.toml`, what the locked dependencies need; CI checks it). Raise either
on purpose, in its own commit.

```sh
cargo build --workspace
cp config.example.toml config.toml                   # keep only what you have
cargo run -p paaped -- --config config.toml --check
cargo run -p paaped -- --config config.toml          # http://localhost:8080
cargo run -p paapeos-cli -- --url http://localhost:8080 status
```

To look at the visual shell with every module full, without a lab of your
own: `cargo run -p paaped --example shell_lab -- /tmp/paapeos-lab` (after
`cargo build -p paaped`) prints the shell's address and a token. A change to
the shell passes its browser test: `PAAPEOS_SHELL_CHROMIUM=$(command -v
google-chrome) cargo test -p paaped --test shell_browser` (it builds on
`cargo build -p paaped --examples`).

No test needs a network or a real service: parsing lives in pure functions
tested against JSON fixtures, and the web layer is tested in memory.
What only a real product can prove has [tests of its own](#live-tests).

## How a change reaches main

paapeOS uses GitHub Flow. `main` is always releasable and only moves through
pull requests with green checks. Cut one short-lived branch per change from
the latest `main` (`feat/<topic>`, `fix/<topic>`, `docs/<topic>`,
`chore/<topic>`), commit every step that builds, open a pull request, and
merge it when CI passes; the branch is deleted after the merge. CI runs on
pull requests and on `main`, not on bare branch pushes; to run the Linux
checks before there is a pull request, push the branch as
`check/all/<name>` too (`.github/workflows/branch.yml`). A release is a
`vX.Y.Z` tag on `main`.

## Live tests

The workflow `live` tries adapters against the real products, and code on
systems its author does not have. It is not part of `ci` and never a required
check.

```sh
gh workflow run live.yml --ref <branch> -f only=personal/miniflux   # or a target, or nothing: everything
gh workflow run live.yml --ref <branch> -f latest=true              # the products' moving image tags
git push origin HEAD:check/linux/<task>                             # compile and lint a branch on Linux
git push origin HEAD:live/check/android/<task>                      # the agent, for Android
git push origin HEAD:live/personal/miniflux                         # the same as `only`, while live.yml is not on main
git push origin HEAD:live/android/phone/<task>                      # the Android client, walked on a telephone
```

It also runs every Monday, with the moving tags, and on a pull request, for
the products whose script or test it changes. Delete a branch pushed to ask
for a run once it has answered.

To add a product, write two files; there is no list to edit.

1. `.github/live/<target>/<product>.sh` starts it, waits for it, makes the
   account through its own API or command, gives it something to read, and
   appends what the test needs to `$GITHUB_ENV`: `PAAPEOS_LIVE_<PRODUCT>_URL`,
   `PAAPEOS_LIVE_<PRODUCT>_TOKEN_FILE` and others of its own.
   `.github/live/_lib/common.sh` has the helpers. Pin images by digest
   (`LIVE_LATEST=1` asks for the moving tag of the product's own), publish
   ports on `127.0.0.1` only, make passwords up in each run and never print
   one.
2. `crates/paapeos-providers/tests/live_<target>.rs` has a test named after
   the product, with `_` for `-`. `tests/live/mod.rs` finds the product and
   builds its adapter from a `[[services]]` entry, as the server does.
   Without the product the test says it was skipped and passes; in the
   workflow (`PAAPEOS_LIVE_REQUIRED`) that is a failure.

A file or directory whose name starts with `_` is a shared helper. A script
may leave files in `live-artifacts/` to be uploaded: never a secret. Comments
at its top change the defaults:

| Comment | Default |
|---|---|
| `# runs-on: <label>` | `ubuntu-latest` |
| `# test: <package> <test target> <filter>` | `paapeos-providers live_<target> <product>`; `# test: none` when the script is the whole proof |
| `# when: by hand` | with every run; this one only by its name, for a script that takes long |
| `# cache: <cache-key>-<job id>` | the cargo cache of the live jobs; this reads another job's |

When a product answers what its adapter did not expect, repair the adapter in
the same change, with the real answer, cleaned of anything private, as a
fixture. Then give it a row in
[the adapter reference](docs/reference/adapters.md#tried-against-live-products).
These scripts are CI, not product, as `packaging/*/test.sh` are.

## Before you open a pull request

Every item below runs in CI; run them locally first:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked                      # unit, integration and doc-tests
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo deny --all-features --locked check             # cargo install cargo-deny --locked
```

`cargo deny` checks the dependencies against `deny.toml`: RustSec advisories,
licenses (permissive only), duplicate versions and sources (crates.io only).
GitHub Actions in `.github/` are pinned by full commit SHA with the version
in a comment; Dependabot proposes updates every week.

And check that:

- **Docs come with the code.** Every public item has a one-line summary, then
  the details, `# Errors` on every function that returns `Result`, `# Panics`
  when it can panic, and an `# Examples` doc-test for the main types and
  functions. Lints deny a missing doc in every crate. Use `no_run` for examples
  that need the network, and `?` rather than `unwrap()`.
- **The reference stays true.** A new route needs its row in
  `docs/reference/api.md`, a new MCP tool its row in `docs/reference/mcp.md`,
  a new command its section in `docs/reference/cli.md` and its row in
  `docs/reference/cli-tui-parity.md`: tests fail otherwise. A new
  configuration key goes in `docs/reference/configuration.md` and
  `config.example.toml`; a new adapter in `docs/reference/adapters.md`.
- **Texts are translated.** Any text a person reads goes in
  `locales/en.toml`, `es.toml` and `pt.toml`; a test fails when a key is
  missing in one of them.
- **The changelog says what changed**, for people, under `[Unreleased]` in
  [CHANGELOG.md](CHANGELOG.md) (Keep a Changelog: Added, Changed,
  Deprecated, Removed, Fixed, Security). Releases are planned from it: a
  pull request without an entry does not pass, unless it has the label
  `no-changelog`.
- **A test leaves nothing behind**: what it writes goes in a
  `tempfile::TempDir` named `paapeos-*` and held for as long as the test (CI
  fails when the temporary directory keeps one; `PAAPEOS_KEEP_TEST_FILES=1`
  keeps the server's state and the browser's profile of a failed browser or
  end-to-end test).
- **Nothing is made up.** paapeOS shows what services report. Do not add
  default or placeholder values to make a screen look complete.
- **A port is one test's until it is over**: a server of the test itself listens
  on port 0 and says which it got. A program whose address is written before it
  starts takes a `Port` (`crates/paaped/tests/support/port.rs`), held for as
  long as the test; never one the system gave and the test let go. Where nothing
  must answer is `127.0.0.1:1`.
- **Nothing personal.** Examples and tests use made-up names
  (`homelab.example`, `example.internal`) and documentation addresses
  (`10.0.0.x`, `192.0.2.x`), never a real network, person or secret.

Read [the architecture](docs/explanation/architecture.md) first: it says
where a change belongs. A structural decision gets an
[architecture decision record](docs/adr/README.md).

## Commit messages

Only people may be credited as authors, committers or signers. Never
attribute work to a model or tool in Git identity fields, commit messages,
signatures or trailers, including `Co-Authored-By` and `Signed-off-by`.
Omit generation credits, session links and tool references from commits,
pull requests and comments. This rule overrides attribution defaults.
Check the author, committer and full message before pushing.

Commits follow [Conventional Commits](https://www.conventionalcommits.org):

```text
<type>(<optional scope>): <what changes, in the imperative>

<optional body: why, and anything a reviewer needs>
```

| Type | For |
|---|---|
| `feat` | a new capability for users |
| `fix` | a bug fix |
| `docs` | documentation only |
| `refactor` | a change that neither fixes a bug nor adds a feature |
| `perf` | a change that makes something faster or lighter |
| `test` | tests only |
| `ci` | the workflows |
| `style` | formatting |
| `chore` | anything else (lock file, tooling) |

The scope is the crate without its prefix when it helps (`core`, `app`,
`providers`, `web`, `store`, `client`, `cli`). A change that breaks the
configuration file, the JSON API or a public Rust API says so with `!`
(`feat(core)!: ...`) and a `BREAKING CHANGE:` paragraph. Keep commits small
and each one green.

## Releases

Maintainers release by tag; see [how to publish a release](docs/how-to/publish-a-release.md).
