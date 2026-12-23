# 46. The television client on Android TV: the same module, in an installed application

Date: 2026-12-19. Status: accepted. Builds on [ADR 38](0038-television-client-on-tizen.md).

## Context

The roadmap's television work is one Rust module (`crates/paapeos-tv`)
driving a remote control over screens drawn from the server's blocks,
built first as a prototype for Samsung televisions (Tizen). Android TV
televisions run installed applications instead of web packages, and the
roadmap says the Android TV client shares everything with the television
client but the player and the packaging.

## Decision

**The same WebAssembly module, packaged as an Android application.**
`paapeos tv pack-android` writes a signed `.apk`: the page, style sheet
and module of `crates/paapeos-tv/app` under `assets/`, a manifest with a
leanback launcher entry, and a small Java host (two activities) compiled
and dexed with the Android SDK's own tools, which the packer — a Rust
program, like the rest of the packaging — invokes. The packer never
writes a household into the repository: the server's address and what the
diagnosis page tries are filled into the copy that goes into the
application, as with the Tizen package.

**The host is a WebView and a bridge, nothing more.** `MainActivity`
shows the page full-screen and puts `paapeosAndroid` on it: leaving the
application, opening an address or another application by intent, and
the player. The back key is given to the page with the code the module
already reads, so going back one place and leaving at the first one stay
the module's rules. The page is a file of the application while the
server is a remote origin, so the WebView allows file URLs to reach it;
the application opens only the server it was packed with.

**The player is the host's.** There is no `AVPlay` on Android: the
diagnosis page's player check asks the bridge instead, and a separate
`PlayerActivity` opens the address in a `MediaPlayer`, plays three
seconds, tries the second audio track and the first subtitle, and
answers with what it found. Opening another application is an intent
through the same bridge, and an address a card leads to is opened in
another application rather than refused.

**Signing is the packer's, with the owner's key when given.** With no
`--keystore` a debug keystore is made in the staging directory and
thrown away with it, so the application installs for trying; with one,
its alias is `--key-alias` and its password comes from
`PAAPEOS_ANDROID_KEYSTORE_PASSWORD`, never an argument.

**A release carries it ready.** `paapeos-android-tv-<version>.apk` has no
server in it, asks for the address when it starts, and keeps it in the page's
storage. It is `org.paapeos.tv`, an application apart from the phone's, with
the version codes of the same table (`packaging/android/version-codes.txt`).
One job makes it unsigned (`pack-android --unsigned`) from the release's module
file, and the job that holds the project's key, which builds nothing, signs it
and reads it back: the id, the version, no debugging, a banner, and no server.
The module file, `paapeos-tv-module-<version>.zip`, has all a package is made
from, for a Samsung television too; its pictures are drawn in
`crates/paapeos-tv/art` and rendered when it is written.

## Consequences

- One module draws and navigates on Tizen and on Android TV alike; a new
  service appears on both with no new package, as ADR 38 intended.
- The Java host is the only product code that is not Rust besides the
  install scripts: two activities that hold no rule, only the platform.
- CI packs the application and checks its leanback entry, so the
  packaging cannot rot unnoticed; installing it on a television and
  photographing the diagnosis page remain the owner's step, as on Tizen.
- The TV module signs in by device approval (ADR 12): the home screen
  asks for a code, shows it for a person to approve, collects the
  credential and keeps it in the page's storage, and sends it as a
  bearer token on the requests.
- `usesCleartextTraffic` is on, because a household server is commonly
  reached over plain http on its own network; the address the
  application was packed with is the operator's choice, and the
  diagnosis page says when it is http rather than https.

## Alternatives

- **A native Rust activity** (a Rust windowing toolkit rendering the
  blocks itself): a second drawing and text layout to write and keep,
  for a client whose rules already run in the module.
- **The server serving the television page**: no packaging and no
  reinstall to update, but the television's interfaces may not be given
  to a remote page, and the server would carry a front end (ADR 38).
- **Packaging by hand with Gradle**: a second build system to keep for
  two activities; the SDK's own command-line tools, invoked by the
  packer, are enough and are checked in CI.

