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
tested against JSON fixtures, and the web layer is tested in memory. Adapters
meet the real products in a workflow of their own, `live.yml`, which also
compiles a branch on Linux for whoever has another system: see
[`.github/live`](.github/live/README.md).

## How a change reaches main

paapeOS uses GitHub Flow. `main` is always releasable and only moves through
pull requests with green checks. Cut one short-lived branch per change from
the latest `main` (`feat/<topic>`, `fix/<topic>`, `docs/<topic>`,
`chore/<topic>`), commit every step that builds, open a pull request, and
merge it when CI passes; the branch is deleted after the merge. CI runs on
pull requests and on `main`, not on bare branch pushes. A release is a
`vX.Y.Z` tag on `main`.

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
- **Nothing is made up.** paapeOS shows what services report. Do not add
  default or placeholder values to make a screen look complete.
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
