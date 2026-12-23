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

**Buttons.** `button(&manifest, "remove", [("title", "Docs")])` is a cell that runs
one of the app's own actions; paapeOS writes its label and its question from
the manifest ([the rules](../../docs/reference/app-manifest.md#buttons)).

**Forms.** `form(&manifest, "add", "Add a bookmark", [("url", "https://")])` asks
a person for the parameters of an action, for a widget that lists `form`; paapeOS
writes the fields from the manifest
([the rules](../../docs/reference/app-manifest.md#forms)).

**Who asks.** `Caller::person` is an opaque key of the person a call is made
for, the same on every device of theirs and this app's alone: keep a person's
data by it, and show nothing personal when it is `None`. `Caller::actor` is
the name the caller signs in with (`ana`, `ana/phone`), for your records
only, never a person ([one person's data](../../docs/reference/app-manifest.md#one-persons-data)).

Start with `paapeos app new <dir>`, and read
[Write an app from zero](../../docs/how-to/write-an-app-from-zero.md). A
complete example is [`examples/apps/bookmarks`](../../examples/apps/bookmarks).
