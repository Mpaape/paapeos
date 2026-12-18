# 41. The Android client in Rust: egui/eframe, drawn from the blocks, one crate

Date: 2026-12-18. Status: proposed.

> Under review. The application's issue now asks for the visual shell opened
> in the system's web view, the same interface as on the desktop, instead of
> the screens redrawn with egui. Until that is decided, this record describes
> only the skeleton in `crates/paapeos-android` and its CI build.

## Context

The roadmap asks for native clients for Android, desktop and Android TV on
top of `/api/v1/` and the block contract. This record is the study behind the
first slice of the Android client (`crates/paapeos-android`): an application in
Rust, in a crate of its own, that signs in by device approval without a token
typed anywhere ([ADR 12](0012-remembered-devices.md)), keeps the credential in
the Android key store, and draws the navigation and one module's screen as the
blocks the server sends ([ADR 19](0019-screens-are-the-front-end-contract.md)),
through `paapeos-client`. It holds no rule of its own: what is shown, in which
language, and who may press what are the server's.

The premises of the project bind the choice. The client is Rust, like every
front end (`AGENTS.md`); it draws a screen the kernel already built, so the
toolkit only lays out text, tables, cards, buttons and forms. The repository is
Apache-2.0 and its `deny.toml` allows only permissive licences. The oldest Rust
that builds the workspace is 1.90 (`rust-version`), and CI checks it.

## Decision

### 1. egui/eframe is the toolkit

- **egui/eframe** (immediate mode, `eframe` the window/event framework). It
  compiles one code base for Android, Windows, macOS and Linux, so the desktop
  client of the same slice shares the crate and the host build keeps the checks
  honest (clippy, tests, docs run on Linux). It renders its own text and
  widgets — no web view, no JavaScript. `MIT OR Apache-2.0`. Android support
  has been in `eframe` for years and is the path its own template documents.
- Version **0.33** is pinned: 0.34 and later declare Rust 1.92 or newer, above
  the workspace's 1.90, so they would fail the minimum-Rust check. 0.33.3 asks
  for 1.88.
- The app is a `cdylib` driven by `android-activity` (NativeActivity), built
  and packaged with **cargo-apk**, so the debug APK comes from `cargo` alone:
  no Gradle, no Java or Kotlin, no second build system to keep in step.

### 2. NativeActivity, not GameActivity

`android-activity` offers two base classes. **NativeActivity** needs no Java at
all — the pure-Rust path — but has no built-in soft-keyboard input.
GameActivity needs a Gradle build and `androidx.games` to compile and link. The
client does not need a keyboard for its first slices: a person signs in by
approving a short code shown by the app from a device already signed in, so no
token is ever typed into it. The server address is not typed either; it is set
when the app is installed. NativeActivity keeps the crate pure Rust; a move to
GameActivity stays open if a later slice needs a soft keyboard.

### 3. One crate, nothing else touched

`crates/paapeos-android` depends on `paapeos-client` and `paapeos-core` only,
plus the toolkit. No other crate changes; the workspace picks the new crate up
through `members = ["crates/*"]`.

## Consequences

- The debug APK is built by the `android` CI job from `cargo apk build`, and
  uploaded as an artifact. Nothing in the product path depends on the Android
  SDK or the NDK except that job.
- The same crate builds for Linux (a desktop binary) so `clippy`, the unit
  tests and `cargo doc` still cover the client's rules on the host; the
  Android-only entry point is `#[cfg(target_os = "android")]`.
- The few texts the app itself owns (its menu, "retry") are the app's, in its
  own files; every screen text comes from the server already translated.
- Drawing unknown blocks as nothing and unknown cells as a dash, opening places
  with `/api/v1/ui/open`, running commands with `/api/v1/commands`, and storing
  the credential in the Android key store are the slices that follow this one;
  this record only fixes the stack they build on.

## Alternatives

- **Slint**: declarative, and the fittest for "draw these blocks", but the
  crates are GPL-3.0, which `deny.toml` refuses and which cannot be combined
  with an Apache-2.0 product without relicensing the whole client.
- **Dioxus**: React-like, permissive, but its mobile renderer is a web view
  (`wry`), which reintroduces HTML and JavaScript where the project draws with
  Rust, and its Android story is the least mature of the three.
- **Tauri v2**: a web view with a JavaScript front end; against the premise of a
  Rust front end, and a larger surface than a thin client needs.
- **Bevy**: a game engine; the client draws text and tables, and Bevy brings a
  far larger engine for none of that.
- **Gradle with `cargo ndk`**: the standard Android build, but a second build
  system and Java to keep in step, for a client that can be built by `cargo`
  alone.
