# Why Rust

paapeOS is written in Rust from the server to the command line. This page
explains why, and what it costs.

## What a homelab panel needs

- **To run anywhere, small.** A homelab is a few small machines, often
  arm64 next to amd64. The panel should be one file you copy, with no runtime
  to install and little memory to spare.
- **To stay up when everything else is down.** It is the page you open when
  something is broken, so it must not be the thing that broke.
- **To talk to many services at once** without one slow service holding a
  page.
- **To be safe to expose on the home network**, with tokens, an audit log and
  parsers fed by whatever a service answers.
- **To be maintained by one person** for years, with changes that do not
  quietly break a client.

## How Rust answers them

- **One static binary.** `paaped` is built for `x86_64` and `aarch64` against
  musl, with TLS by rustls; the container image is that binary and CA
  certificates on a distroless base, nothing else. No interpreter, no
  garbage-collected runtime, no external database: its own state is an
  embedded [redb](https://www.redb.org) file.
- **No crashes from the usual suspects.** Memory safety without a garbage
  collector, and `unsafe_code = "forbid"` in every crate of the workspace.
  Outside tests the code does not `unwrap` provider answers: every parser
  returns a typed error that ends up on screen as a failed section.
- **Concurrency that is checked.** The use cases ask every provider at once
  with `tokio`, each call with a time limit; the compiler refuses data races,
  so the caches shared by pages, the API and MCP need no hope.
- **Types as the contract.** The server writes JSON from the same
  `serde` types a Rust client reads it back into (`paapeos-client`), and the
  terminal interface draws the same screen types as the web. A field changed
  on one side breaks the build on the other, not a user's screen.
  `#[non_exhaustive]` marks the enums that are expected to grow.
- **One language for every front end.** The server, the web renderer
  (`maud`), the command line (`clap`) and the terminal interface (`ratatui`)
  share the kernel crates instead of re-implementing them.
- **Documentation and tests in the toolchain.** `missing_docs` is denied,
  examples in the documentation run as tests, and `cargo clippy` with
  `-D warnings` runs on every push.

## What it costs

- **Compile times.** A build from scratch takes minutes on a small machine;
  CI caches dependencies.
- **A smaller pool of contributors** than a scripting language would have,
  and a steeper start for them. The architecture keeps the common changes
  (a new adapter, a new screen) to one crate and a pattern to copy.
- **A minimum Rust version** (`rust-version` in `Cargo.toml`) that follows
  what the locked dependencies need; CI checks it.

## Alternatives

- **Go** gives a static binary and easy concurrency too. What Rust adds here
  is the typed contract shared with the clients (`serde` both ways),
  `ratatui` for the terminal, exhaustive matching on the domain's enums, and
  every piece in one language.
- **A WebAssembly front end** (Leptos, Yew) was set aside in favour of
  server-rendered HTML; see [ADR 2](../adr/0002-server-rendered-interface.md).
