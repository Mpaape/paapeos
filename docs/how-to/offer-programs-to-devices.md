# Offer programs to your devices

The server can keep programs, such as the Android client, for the devices of
the network ([ADR 59](../adr/0059-updates-of-apps-and-programs.md)). It
downloads them once and checks them; a phone then takes them from your
server and needs no route to the internet. Each program has a version and
decisions of its own among the server's [updates](../reference/updates.md).

## The Android client is there by default

A server with `[state] path` keeps the project's Android client of its own
version, and checks it against the signed sums of that release. It needs
nothing else turned on. Until the file is there, `/get` leads to the project's
release; when the server has no route to it, the page says that the application
is not available. To keep none:

```toml
[updates]
keep_clients = false
```

Set it before you forget the Android client, or the server keeps it again. The
rest of this page is for the other programs, and for a client that is newer than
the server.

## 1. Read the project's index

```toml
[state]
path = "/var/lib/paapeos/state.redb"

[updates]
enabled = true
apply = true        # so that you can update what is kept

[updates.sources]
index = true        # what the project publishes
```

Programs are kept beside the state file, in `<[state] path>.programs/`,
which only the server's account may read. Without `[state] path` nothing can
be kept, and the screen says so. A program takes the disk space of up to two
of its versions; one file is at most `[updates.limits] file_mib`.

Check and restart, then look at the index:

```sh
paaped --check
paapeos updates scan
```

An index somebody else publishes goes in
[`[[updates.indexes]]`](../reference/configuration.md#updatesindexes). It is
not signed: add it only if you trust whoever serves it.

## 2. Keep a program

On the **Updates** screen, under **Programs that could be kept**, press
**Keep** beside it, or:

```sh
paapeos updates keep paapeos android
paapeos updates programs
```

Only an operator may, and it is written in the audit log. It answers when
the download has ended, which may take minutes.

## 3. Install it on a phone

The project's applications are at `https://<your server>/get`, and nobody has
to sign in for them: the sign-in page leads there with **Download the
application**. The one for the device you open it with comes first. On a phone
with Android the download starts and the page shows the steps, with the
permission that Android asks for the first time; **Open the application** then
opens it with the server's address. On a computer the page shows its address as
a QR code, to go on with the phone. One address may download 6 times a minute
and 30 an hour.

Who is signed in also finds there every other program the server keeps;
`android-x86_64` is only for a phone with an Intel or AMD processor.

An invited phone gets the application from its
[invitation](sign-in-on-a-new-device.md): the page the invitation opens
offers **Get the application**, which does not use the invitation up. Install
it, go back to that page and press **Open in the application**, all
within the ten minutes the invitation lasts.

The applications open the visual shell, so set `shell = true` in `[server]`:
with it off, the page says so. An iPhone or an iPad has no package: there the
page gives the steps that [install paapeOS from the
browser](install-as-app.md#iphone-and-ipad-safari).

Once installed, the client asks the server automatically for a newer version, for
members too: any signed-in device may read what is kept and download it.

## 4. Update it

When the index lists a higher version, the program's item says so. The
devices are still offered the version kept until you update it, from the
item's page or with:

```sh
paapeos updates apply program:programs/paapeos/android
```

It never updates automatically unless a rule or your choice for the item says
`auto`. A download that fails, or a file that is not the one listed, leaves
the old version on offer.

The version before stays on the disk:
`paapeos updates restore program:programs/paapeos/android` offers it again.
A phone that already has the newer one keeps it: Android does not go back to
an older version.

## 5. Stop keeping it

```sh
paapeos updates forget android
```

This removes its files from the server. The phones keep what they installed,
and are offered nothing newer.

## What is checked, and by whom

| Who | Checks |
|---|---|
| The server | that the project's index is the one listed in the signed checksums of its release; that the program works with the server's version; the size and the SHA-256 of every file, before any is offered |
| The Android client | the size and the SHA-256 again, the application's name, its version and its signing key, before it opens the installer |
| Android | that the package is signed with the key of the one installed, and is not older |

The first time you install the client there is nothing to compare its key
with: what you trust then is your server and the index it read.
