# paapeos-app-sdk

Write a [paapeOS](../../README.md) app in Rust. An app is a program of its
own that speaks the app protocol `paapeos-app/1` over HTTP: paapeOS asks it
for its manifest, its screens, its events and its search results, and asks
it to carry out actions paapeOS already checked and audited (ADR 14). This
crate is part of the public contract (ADR 21).

- **Types** of the protocol: what the core sends and what the app answers,
  and the screen blocks, re-exported from the core.
- **The secret check**, in constant time, with the secret read from an
  environment variable or a file at each call.
- **A router** (feature `router`, on by default) that serves every route of
  the protocol for a type that implements [`App`], and `run` to serve it.
- **An event cursor**, [`EventLog`], that pages events the way the core
  asks for them.

Start with `paapeos app new <dir>`, and read
[Write an app from zero](../../docs/how-to/write-an-app-from-zero.md). A
complete example is [`examples/apps/bookmarks`](../../examples/apps/bookmarks).
