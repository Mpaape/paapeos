# How to write an app from zero

This guide writes an app for paapeOS outside this repository, in Rust, on
the app SDK (`paapeos-app-sdk`), runs it, checks it and installs it. An app
is a program of its own that speaks the app protocol over HTTP: nothing is
loaded into paapeOS, which asks the app and reads every answer as untrusted
data ([ADR 14](../adr/0014-app-protocol.md),
[ADR 21](../adr/0021-public-contract-and-extension.md)). An app written in
another language speaks the same protocol: see
[build an app served over HTTP](build-an-http-app.md).

The complete example of this guide is
[`examples/apps/bookmarks`](../../examples/apps/bookmarks): a Cargo
workspace of its own that depends on the SDK alone. The test
`crates/paaped/tests/app_sdk_end_to_end.rs` builds it, checks it, installs
it into a real server and uses it, and fails when a shell block of this guide
has a `paapeos` command that it did not run.

## Before you start

- Rust (the version in `rust-toolchain.toml` or newer) and `paapeos`, the
  command line.
- For the last step, a paapeOS server where you are an operator, with
  `[app_platform] enabled = true`.

## 1. Start the app

```sh
paapeos app new bookmarks
cd bookmarks
```

This writes a whole repository
([ADR 67](../adr/0067-apps-live-in-repositories-of-their-own.md)), and
checks the manifest before it writes:

| File | What |
|---|---|
| `Cargo.toml` | a workspace of its own, depending on `paapeos-app-sdk` from this release's git tag; the oldest Rust, the licence, no `unsafe` |
| `paapeos-app.toml` | the manifest: identity, section, levels, one widget, two actions |
| `src/main.rs` | the app: one screen that knows which person asks, and a button with the one that takes it back |
| `.gitignore` | `/target` and the secret of `deploy/compose.yaml` |
| `README.md` | what the app is, how to run, check and release it, and a heading for the open programs you looked at |
| `AGENTS.md` | the rules for whoever changes it |
| `CHANGELOG.md`, `.gitattributes` | the changes of each version, merged without conflicts |
| `rust-toolchain.toml` | the Rust that builds it |
| `tests/manifest.rs` | the manifest is one paapeOS reads |
| `.github/workflows/ci.yml` | format, lints, tests, then `paapeos app validate` and `app check` |
| `.github/workflows/release.yml` | on a tag: the programs, the image, the index and the release |
| `Dockerfile`, `deploy/compose.yaml` | the program in a container, with example values |
| `LICENSE` | Apache-2.0 |

`--id` names the app (the directory's name by default); `--sdk-path`
points at a local checkout of the SDK instead of git; `--license none`
leaves the licence out; `--bare` writes `Cargo.toml`, `paapeos-app.toml`,
`src/main.rs` and `.gitignore` alone. To release the app, see
[publish an app from your own repository](publish-an-app-from-your-own-repository.md).

## 2. Say what the app offers

The manifest is the contract between the app and paapeOS: every level
needs its declaration, and every declaration its level
([manifest reference](../reference/app-manifest.md), or
`paapeos docs app-manifest`). The bookmarks app shows a table, has two
actions, reports an event and answers search:

```toml
[app]
id = "bookmarks"
version = "0.1.0"
name = "Bookmarks"
section = "apps"
icon = "apps"
levels = ["shortcut", "health", "screen", "actions", "notifications", "search"]

[permissions]
notify = true

[[widgets]]
id = "bookmarks"
placement = "section"
title = "Bookmarks"
screen = "bookmarks"
blocks = ["table", "notice"]

[[actions]]
id = "add"
label = "Add a bookmark"
role = "operator"
confirm = "Add {title}?"
audit = { verb = "bookmark.add", target = "bookmark {title}" }
```

Check it as you go, without a server:

```sh
paapeos app validate .
```

A broken rule names the field, and the command exits with 6:
`manifest field actions[0].params[1].max_length must be from 1 to 1024`.

## 3. Answer the protocol

Implement [`App`] for a type of yours. Only `manifest` is required; every
other method answers "nothing" until you write it. The router has already
checked the secret when a method is called.

```rust
impl App for Bookmarks {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    async fn screen(&self, caller: &Caller, screen: &str) -> Result<ScreenAnswer, AppError> {
        // Blocks, in the reader's language (caller.lang).
    }

    async fn action(&self, _: &Caller, action: &str, request: ActionRequest)
        -> Result<ActionAnswer, AppError> {
        // Already checked and audited by paapeOS; request.text("title").
    }

    async fn events(&self, _: &Caller, after: &str) -> Result<EventsAnswer, AppError> {
        Ok(self.events.page(after))
    }
}
```

| Method | When paapeOS calls it | Answer |
|---|---|---|
| `screen` | a person opens a widget | `ScreenAnswer::new(blocks)`: only the block kinds the widget declares are kept |
| `action` | a person who may runs a granted action | `ActionAnswer::succeeded(..)`, `::failed(..)` or `::failed_at(param, ..)`; a retry with the same `request_id` gets the first answer, without calling you again |
| `file` | a person chose a photograph or a file for a `photo` or a `file` parameter | your own name for it, kept for `caller.person`; the action then has it as `request.file("name")` |
| `picture` | a person looks at a card with a `picture` | the bytes, for the person whose it is; `AppError::NotFound` for anybody else |
| `events` | at most once a minute | `EventLog::page(after)`: an `EventLog` keeps the cursor for you |
| `search` | a person searches | `SearchAnswer`, of the kinds `[search]` declares |
| `healthy` | the `[health]` path | `true` by default |

The blocks are the core's own (`paapeos_app_sdk::ui`), so what you send is
exactly what every front end draws. Send data, not markup: paapeOS drops
links that are not `http` or `https`, and every command but a button or a form
of one of your actions. `button(&self.manifest, "remove", [("title", title)])?`
makes that cell; its label and its question come from the manifest
([the rules](../reference/app-manifest.md#buttons)). `form(..)` asks for the
parameters of an action ([its rules](../reference/app-manifest.md#forms)). When what
was written in one field is why the action fails, answer
`ActionAnswer::failed_at("url", "The address must start with https://.")`: the
sentence is read under that field, with what was written still there. Write it in
`caller.lang`, for the person who reads it.

### Ask for a date, a number, a file

Beside text, a parameter may be a `date`, a `decimal`, an `amount`, a `choice` whose
options you offer (`options = "app"`), a `photo` or a `file`
([their keys](../reference/app-manifest.md#actions)). `request.date("read_by")` and
`request.decimal("minutes")` give exact values. A number with `from`, `to` and `step` is
set on a ruler when the form starts at a value: fill it with the last one.

```rust
async fn file(&self, caller: &Caller, file: FileSent) -> Result<String, AppError> {
    // Keep file.bytes for caller.person; answer a name of your own.
}

async fn picture(&self, caller: &Caller, id: &str) -> Result<Vec<u8>, AppError> {
    // The bytes, only for the person whose picture it is.
}
```

paapeOS keeps nothing of a file. Your app does: drop one that no action claimed within
an hour, refuse a name that is not the caller's, and say what you keep. A photograph may
hold the place and the hour a camera wrote in it.
`examples/apps/bookmarks/src/fields.rs` has all of them.

### A list a person reads at a glance

`row(title)` makes a card for a `cards` block of style `row`:

```rust
use paapeos_app_sdk::ui::Mark;
use paapeos_app_sdk::{row, RowExt};

row("Walk").mark(Mark::Active).value("3 of 5 km").progress("How far", 60.0)
```

`days(title, first, series)` is a board of days and `chart_by(every, first, ..)` a
chart by days, weeks or months. You say which day is the first; paapeOS writes
every name and summary in the reader's language
([how each is drawn](../reference/blocks.md#cards)).

### Telling one person

Build every event with `AppEvent::new`. `for_person` makes it a notice for the
person whose key `caller.person` gave you, and `opens` says where it leads:

```rust
use paapeos_app_sdk::AppEvent;

self.events.append(
    AppEvent::new("due", "lease", "The lease ends on Friday.")
        .for_person(person)
        .opens("unread", None),
);
```

Only they read it, once they turned **Notices for me** on for your app. Keep the
title of the event in the manifest free of anything personal: it is what a
message outside paapeOS says ([the rules](../reference/app-manifest.md#a-notice-for-one-user)).

### Places

The example has screens of its own besides its table in the section: the manifest
lists two in `places`, and a third, the detail of one bookmark, is opened by a row.
`place_of` builds the target of a row, and `screen_item` answers it:

```rust
Card {
    title: item.title.clone(),
    target: Some(place_of(&self.manifest, "one", name(item))?),
    ..Card::default()
}

async fn screen_item(&self, caller: &Caller, screen: &str, item: Option<&str>)
    -> Result<ScreenAnswer, AppError> {
    // "one" with Some(item) is one bookmark; without it, say what to do.
}
```

`main_button(form(..)?)` gives the two blocks of the screen's main button, and
`main_opens(&self.manifest, "one")?` one that opens another screen. `place(..)` in the
`then` of a button's command is where to go once it is done: removing a bookmark goes
back to the list. What each device draws of it is paapeOS's
([the rules](../reference/app-manifest.md#places)).

## 4. Run it

```sh
PAAPEOS_APP_SECRET=dev PAAPEOS_APP_ADDRESS=127.0.0.1:8080 cargo run
```

`main` reads the manifest with `include_str!`, the secret with
`Secret::from_env()`, and calls `paapeos_app_sdk::run`. In production, use
`PAAPEOS_APP_SECRET_FILE`: the file is read again at each call, so the app
can start before it is installed and pick the secret up when it is written.

## 5. Check it

```sh
PAAPEOS_APP_SECRET=dev paapeos app check http://127.0.0.1:8080
```

`check` asks every route the manifest declares and reads each answer as
paapeOS would:

```text
✓ manifest — bookmarks 0.1.0 is a valid manifest (http entry; ...)
✓ entry — served over HTTP (paapeos-app/1)
✓ health — /healthz answered HTTP 200
✓ secret (no secret) — refused with HTTP 401
✓ secret (a wrong secret) — refused with HTTP 401
✓ screen bookmarks — 1 block(s)
✓ events — no events yet
✓ search — 0 result(s) for "aa"
· action add — not called: an action changes something; run it from paapeOS once installed
```

It never runs an action. It exits with 6 when a check fails, so it fits a
CI job of the app's own.

## 6. Install it

On the server, allow the app's address and turn apps on
(`[app_platform] allowed_hosts = ["192.0.2.40:8080"]`), then, as an
operator:

```sh
paapeos app install --endpoint http://192.0.2.40:8080 --grant-action add --grant-notify
```

`--grant-all` instead lists everything the app asks for and grants it after a
yes.

Write the secret it prints where `PAAPEOS_APP_SECRET_FILE` points. Then:

```sh
paapeos app screen bookmarks bookmarks
paapeos app run bookmarks add --param title=Docs --param url=https://docs.example.org/
paapeos app search doc
```

## 7. Keep it working across releases

- Check what the server offers before using it: `GET /api/v1/version`
  answers `api`, `min_client` and `features`; decide by feature, not by
  version number ([compatibility](../reference/compatibility.md)).
- Within v1 the protocol and the blocks only grow: an unknown block or cell
  from a newer server is read as `Unknown`, never as an error.
- Raise `app.version` in the manifest for each release, and
  `paapeos app update bookmarks` on the server.

[`App`]: ../../crates/paapeos-app-sdk/src/router.rs
