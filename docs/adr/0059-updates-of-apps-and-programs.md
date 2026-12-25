# 59. Updates of apps and programs: an index, and items of the updates engine

Date: 2026-12-22. Status: proposed, amended by
[ADR 86](0086-signing-in-without-a-token.md): the project's own clients are
public, and the server keeps its Android client by default.

## Context

paapeOS is several programs (the server, the command, the agent, the desktop
and phone clients) and the apps a person installs (ADR 13). Each should have
its own version, its own notice and its own decision, and a compiled file to
install: updating one must not mean updating the rest
([#115](https://github.com/Mpaape/paapeos/issues/115)).

The engine of [ADR 34](0034-updates.md) already looks, postpones, skips a
version, pins, notifies, applies, puts back and keeps the history, but only
knows images and machines' packages. Releases already carry `SHA256SUMS`,
signed by the release workflow and checked offline
([ADR 43](0043-installers.md)). Nobody is told that an app has a newer
version, and no release carries a signed Android package.

The premises of ADR 34 hold: nothing mocked, no outbound call the operator
did not turn on, and a failed change leaves what was there.

## Decision

### 1. The index: one JSON file

What exists, at which version and with which files is one JSON file on any
static host: [the update index](../reference/update-index.md), format 1, at
most 1 MiB. One file is read whole, checked whole and compared whole with the
one read before; it needs no service of its own, and a release can carry it
and sum it like any other file.

Each entry has a key, a kind (`program` or `app`), a version of its own, the
server versions it works with and, per platform, a file with its size and
SHA-256. A publisher may remove an entry and may not lower a version, nor
publish other files under the same one. One function says so
(`Index::successor`), and both the publishing tool and the server apply it.

Unknown keys are ignored and another format number is refused. An unknown
kind is refused; a platform nobody knows yet is read and never chosen, so
that a program built for a new platform does not stop an older server from
reading the index that says the server itself is old.

### 2. Trust

The project's index (`id = "paapeos"`) is a file of each release, listed in
`SHA256SUMS`, which the release workflow signs. A server reads the index,
takes the release it names, checks that release's signature as ADR 43 does,
and accepts the index only if its SHA-256 is the one the signed sums list. A
mirror of the releases needs no trust of its own, and may be plain `http`; the
files the index lists below the project's releases are then read from it. An
index whose release cannot be checked, for whatever reason, is not trusted.

Somebody else's index has no signature. It is read over HTTPS, every file it
lists has a size and a SHA-256 that must hold, and every screen that shows it
says it is not signed. It can take no other index's id, and `paapeos` is
refused there. An index read over HTTPS may not name an `http` address of the
server's own machine, nor may a redirect lead there: a list written by
somebody else must not make the server call its own services.

A read that lowers a version or changes a published one is refused, and the
last accepted read is kept. That is also what stops an older index, though
genuinely signed, from being served again to a server that saw a newer one.

Anyone may write such an index, and needs no tool of this repository to:
`paapeos app index` writes the index of an app from its manifest, with the
command alone and no server, under the same checks and `Index::successor`.
The project's own index stays the release's (decision 8); the command
refuses its id, `paapeos`.

### 3. Apps and programs are items of the engine of ADR 34

There is no second engine. Two kinds of item are added, `app` and `program`;
what is newer comes from an index, and postponing, skipping, pinning, the
journal of runs and the recovery are those of ADR 34. Neither is updated
without a person unless a rule or a person says so. An entry whose server
range does not include this server is held back with its reason, and what is
installed stays as it is. That comes before anybody's choice, and it is asked
again when a run starts, so an update asked for by a person is refused too.

They are written `app:apps/<index>/<app id>` (`hand` for an app installed by
hand) and `program:programs/<index>/<key>`, and what a run applies is the
entry exactly: key, version and the digest of its files. An updater may say
that its items do not settle; the run then ends at the first healthy read.
The checks of the lab's health hold these runs as they hold an image's.

The server's own item takes its newer version from the project's index too,
when `[updates] self_image` is not set. Its range is not asked: it is about
other programs, and the server cannot be too old for itself.

### 4. An item only follows the index it came from

An installed app or program remembers the index it came from, its id and its
address, and only that index offers it a newer version: with another address under the
same id nothing is offered, and the item says why. An app installed by
hand is never taken over by an entry that happens to have its key, and
nothing new is installed by itself. Installing from an index, and the server
beginning to keep a program, are an operator's confirmed actions.

An operator adds somebody else's index by its address, without a restart. It
is read at once and kept only if it checks, and its id may be neither
`paapeos`, nor `hand`, nor one another index here has. Removing it leaves
what came from it installed and without offers.

An app's manifest is the index's, also for an app served over HTTP, which
must answer at the address the operator gives as the same app. It is used
only when its bytes have the listed sum and it is the app and the version the
entry says; then it passes every check of an install by hand. Nothing is
granted at an install, and an update keeps only the grants the new manifest
still asks for.

The engine does not put an app back to an earlier version: the index lists
one version, and an app that had moved its own data on would not be the one
it was. An update replaces the manifest at once or not at all, so there is no
half-made change to undo. Every manifest is kept for a person to reinstall.

### 5. Looking and telling

An index is looked at only when the operator turned it on or named it. The
server looks every twelve hours (`[updates] index_hours`), a failed look
counting as one, and at once when a person asks. The look goes with the scan,
so `scan_hours` above `index_hours` makes it rarer. An index read from another
address starts again, and one no longer named is forgotten. Why a look failed
is told only to operators.

A newer version is announced once per item and version through
communications; a skipped version is not, and a later one is.

### 6. Programs are kept by the server for the house's devices

When an operator asks, the server downloads a program's files, checks size
and SHA-256, keeps them and offers them to signed-in devices. A phone then
needs no route to the internet: it asks only its server, checks the file
again, and opens the system's installer, which checks the signature.

There is one program per key, from one index. Its record, in the state
store, is what is offered; the files are beside the state file, in
`<[state] path>.programs/<key>/<version>/`. A version is downloaded into a
directory of its own, moved into place once every file is checked, and then
recorded in one write, so a server stopped at any moment still offers a
whole version; what no record names is removed at the next start. The record
also holds the version before, with its files, so that a run can be undone,
or a person can return to it, without asking the index.

What is kept is for every signed-in device, members included, and has no
audience: it is what the index's publisher offers to anybody. A key and a
platform in a request are looked up in the record and never become part of
a path. Everybody finds it at `/get` (the place `programs`): the file for the
device that asks, by its browser, then every one. An iPhone and an iPad have
no package, so there the page gives the steps that install paapeOS from the
browser.

**An invitation is leave to take the application.** Whoever holds a live
invitation ([ADR 40](0040-device-enrolment.md)) is not signed in yet, and may
still download the kept Android package with it (`POST /device/enrol/app`).
Only the files of the program `android` for a platform `android-*` are given.
That neither spends the invitation nor is recorded: it says nothing of the
house but the package, which its publisher offers to anybody. Without a live
ticket nothing tells whether, or which version, anything is kept: any other
ticket, a request from another site and a house that keeps none get one same
page, and an address may try ten times a minute. An invitation lasts ten
minutes, and installing takes some of them, so the page keeps its ticket in
the tab's session storage until it is redeemed or they are over. A script of
this site could read it there, as it could read the form it fills; it is sent
nowhere but in the body of the page's forms, and never kept past the tab.
Offering the package to anybody who asks was refused: a server open to the
internet would tell every visitor what the house runs.

### 7. The signing key and the version code

Android installs an update only over an application signed with the same key.
The release workflow signs the packages with a key kept in the repository's
secrets, in a job that runs neither cargo nor Gradle. Without the key a
release has no Android package and says why; it never carries one signed
with a debug or throwaway key.

The version code is derived from the version, so it only grows:
`major * 1 000 000 + minor * 10 000 + patch * 100 + stage`, where the stage
is 99 for a release, `N` for `alpha.N`, `30 + N` for `beta.N` and `60 + N`
for `rc.N`.

### 8. A release writes the index

The job that writes the package managers' files, which has no token, writes
`index.json` too: one entry per program of the release and per app under
`examples/`. It reads the index of the latest release, verified against that
release's signed `SHA256SUMS`, carries over what did not change and applies
`Index::successor`, so a release cannot lower a version or publish other
files under one. Only "not found" means there is no index before.

A program's `server.min` is `<major>.<minor>.0`, or the release itself for a
pre-release before it, since a server at `0.14.0-rc.1` is older than
`0.14.0`. An app without `app.paapeos` works with any server (`0.0.0`).

A program can be released alone, by a tag `<program>-v<version>`; the only one
today is `android`. Its release carries the whole index, whose `release` is
that tag: that program's entry is new, every other one is carried over, and an
app's manifest that changed waits for a full release. So the index of the
latest release always describes everything. The order matters: a server built
before this refuses a `release` that is not `v<version>`, and while such a
release is the latest it loses the news of the whole index, its own next
version included. It keeps the last index it read, tells its operators why the
look failed, and recovers with the next full release. The workflow therefore
refuses the tag until the newest full release can read it. What looks for the
newest release of everything (the package repositories, the installer's check)
takes the newest `v<version>`, not the release marked latest.

### 9. Left for later

Releasing another program than the Android client alone, the Android TV
package in releases, the desktop and television clients saying that a newer
version exists, signatures for other people's indexes, and whatever only a
real phone can show.

**The television has two programs.** `android-tv` is the Android TV
application, of platform `android-tv`, and `tv-module` the file `paapeos tv
pack` makes a package from, of platform `television`: neither name is one a
computer or a phone looks for, so neither is offered as the file for the device
that asks. Both belong to a full release.

## Consequences

- A person sees one list, with one set of decisions, for everything that can
  be updated.
- The index is a second public format to keep: what is in format 1 may only
  grow.
- Whoever adds somebody else's index trusts its server and its owner. The
  screens say so; paapeOS cannot do more without their key.
- A server that keeps a program needs `[state] path` and the disk for it.
- The signing key cannot be lost or replaced without every phone installing
  again.

## Alternatives

- **A second engine for apps and programs.** It would repeat the journal, the
  recovery, the choices and the notices, and a person would have two places
  to decide the same thing.
- **A file per app, or a registry service.** More to fetch, to sign and to
  keep consistent, or a service to run, for a list of a few dozen entries.
- **The phone asking the release host itself.** It needs the internet, and it
  would be a second reader of the index, with its own trust.
- **semver 1.0.28.** The tree has `apps::Version`.
- **sigstore 0.16.0.** The tree already verifies a release offline
  (ADR 43).
- **self_update 1.4.0.** It covers neither Android nor this trust.
- **apk-info 1.1.1.** It needs Rust 1.95 and the minimum is 1.90; the phone
  asks the system about a package.
