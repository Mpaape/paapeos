# How to run paapeOS as a desktop application

`paapeos-desktop` opens the [visual shell](../explanation/visual-shell.md)
in a window of its own on Linux, Windows and macOS, with no tabs and no
address bar. You sign in with your name and your password, or by approval from
a device where you are signed in. It keeps its credential in the system's
vault, and opens the
services your server lists in windows of their own. Why it is built this
way is in [ADR 42](../adr/0042-desktop-client.md).

You need a paapeOS server with the shell on:

```toml
[server]
shell = true
```

and, unless the server is in open mode, a password of yours, or a device already
signed in with a browser to approve this one
([sign in on a new device](sign-in-on-a-new-device.md)).

## Download and install it

Each release carries the program for four systems. Take the file from the
[release page](https://github.com/Mpaape/paapeos/releases) and check it
against the signed `SHA256SUMS` first ([verify a
release](verify-a-release.md)): the files are **not signed by Microsoft or
Apple**, so your system warns about them, and that check is what tells you
the file is the project's.

| System | File |
|---|---|
| Windows 10 and 11, x86-64 | `paapeos-desktop-X.Y.Z-x86_64.msi`, or the program alone in `paapeos-desktop-X.Y.Z-x86_64-pc-windows-msvc.zip` |
| macOS on Apple silicon | `paapeos-desktop-X.Y.Z-aarch64-apple-darwin.tar.gz` |
| macOS on Intel | `paapeos-desktop-X.Y.Z-x86_64-apple-darwin.tar.gz` |
| Linux, x86-64, glibc 2.35 or newer (Debian 12, Ubuntu 22.04 and later) | `paapeos-desktop-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz` |

**Windows.** Open the `.msi` and accept the administrator's question. If
SmartScreen says it protected your computer, choose **More info**, then
**Run anyway**. The program goes in `C:\Program Files\paapeOS Desktop` and
**paapeOS** appears in the Start menu of everyone on the computer; there is
no `paapeos-desktop install` to run. Without questions, from an
administrator's terminal:

```powershell
msiexec /i paapeos-desktop-X.Y.Z-x86_64.msi /qn
```

A newer `.msi` replaces the older one. Remove it under **Settings**,
**Apps**; [sign the device out](#sign-this-device-out) first, since the
package does not remove what the program kept for you.

**macOS.** Unpack the archive, move the program where it will stay, let it
through Gatekeeper (macOS refuses a downloaded program Apple did not
notarise) and add it to your applications:

```sh
tar -xzf paapeos-desktop-X.Y.Z-aarch64-apple-darwin.tar.gz
mkdir -p ~/.local/bin
mv paapeos-desktop-X.Y.Z-aarch64-apple-darwin/paapeos-desktop ~/.local/bin/
xattr -d com.apple.quarantine ~/.local/bin/paapeos-desktop   # "No such xattr" is fine
~/.local/bin/paapeos-desktop install
```

**Linux.** Install the system's webview, WebKitGTK 4.1, which brings GTK 3
with it, then unpack the program and add it to your menu. There is no Debian
or RPM package of it.

```sh
sudo apt install libwebkit2gtk-4.1-0      # Debian, Ubuntu
sudo dnf install webkit2gtk4.1            # Fedora
sudo pacman -S webkit2gtk-4.1             # Arch
tar -xzf paapeos-desktop-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz
mkdir -p ~/.local/bin
mv paapeos-desktop-X.Y.Z-x86_64-unknown-linux-gnu/paapeos-desktop ~/.local/bin/
~/.local/bin/paapeos-desktop install
```

## Or build it

The window uses the webview the system already has, so the program stays
small. Building it on Linux needs the development files of WebKitGTK 4.1
and GTK 3 (Debian and Ubuntu: `libwebkit2gtk-4.1-dev libgtk-3-dev`;
Fedora: `webkit2gtk4.1-devel gtk3-devel`; Arch: `webkit2gtk-4.1 gtk3`).
On Linux the window also needs Rust 1.92 or newer (the GTK crates ask
for it). Windows and macOS need nothing more than Rust.

```sh
cargo build --release -p paapeos-desktop --features window
```

The program is `target/release/paapeos-desktop` (`.exe` on Windows). To
run it, Linux needs WebKitGTK 4.1, which every current desktop
distribution installs or packages; Windows needs the WebView2 runtime,
present on Windows 10 and 11; macOS needs nothing.

## Add it to the menu

The Windows installer has done this already. Whoever ran
`paapeos-desktop install` on Windows before using the installer runs
`paapeos-desktop uninstall` with that program first, or the Start menu shows
two. Otherwise:

```sh
paapeos-desktop install
```

writes, for you alone:

| System | What |
|---|---|
| Linux | `~/.local/share/applications/paapeos-desktop.desktop` and its icon (under `$XDG_DATA_HOME` when set) |
| Windows | a **paapeOS** shortcut in your Start menu, and its icon under `%APPDATA%\paapeos-desktop` |
| macOS | `~/Applications/paapeOS.app`, whose program is a link to the binary you ran |

The entry points at the binary where it is now: move the binary, then run
`install` again. `paapeos-desktop uninstall` removes what `install` wrote
and nothing else.

## The first time

1. Open **paapeOS** from the menu (or run `paapeos-desktop`).
2. Type the server's address, such as `https://paapeos.homelab.example`.
   The address must be `https://`: plain `http://` is refused, since the
   device's credential would cross the network in clear, except for a
   server on the same machine (`localhost`, `127.0.0.1`, `::1`), which is
   reached directly, never through a proxy.
   It is written as `url` in the configuration file of the `paapeos`
   command, so both find the same server; `--url` or `PAAPEOS_URL` skip
   the question.
3. Type your name and your password, and press **Sign in**. The shell opens.
   The program keeps neither of them.

The window asks for a password once some user of the server has one. Before
that, and after **Sign in with another device**, it shows a code such as
`BCDF-GHJK` and a QR code instead. On your phone, scan it, or open **Devices**,
then **Approve a device**, and type the code. Approve it only if this window
shows the same code, and give it a name you will recognise, such as `desktop`.
Within a few seconds the shell opens.

The program now acts as you, or as `<you>/desktop` when it was approved with
that name, and is listed under **Devices** with the others. Its credential is kept in the
Secret Service on Linux (GNOME Keyring, KWallet and others), in the
Credential Manager on Windows, in the Keychain on macOS, never in a file;
the next time, the shell opens straight away.

A Linux desktop with no Secret Service running has no vault: the window
says so after you sign in, keeps the credential until it closes, and
asks again the next time.

## Services in their own windows

A link of the shell that opened in another tab in a browser (a service, a
web app) opens here in a window of paapeOS, titled with the service's name
and its logo, when its address is one your server lists, under
`/api/v1/services` or `/api/v1/apps`. Any other address opens in your
browser, and so does a link inside a service's window that leaves that
service. An application behind [the server's
sign-in](put-apps-behind-the-same-provider.md#way-2-forward-authentication-at-the-reverse-proxy)
opens signed in as you, when you signed in here with your name and password or
the device was let in for you; else it opens in your browser. It also does when the
client knows the server by another address than `server.public_url`. Any other service's own sign-in is its own: its window keeps its
cookies, and paapeOS's credential is never sent to it.

A service's window has no address bar. It holds two web views: a slim bar of
paapeOS, 44 pixels high, with **Back to paapeOS** and **Close**, and the
service's page under it. They are resized with the window, so the bar takes its
own room, never covers the page and the page cannot remove it. Linux, Windows
and macOS place the two views so, and none keeps a native title or menu; a
system whose engine could not place child web views at bounds would keep the
bar as a native title or menu with the same two actions. paapeOS asks for your
password in one place: its own window, before the shell opens, with your
server's address over the fields. A service's window that asks for one is the
service's own, or is imitating paapeOS.

## Films and downloads

A film or a song in Files plays in the window, however large it is: the
program reads it a piece of 8 MiB at a time. Any other file larger than
64 MiB cannot be shown in the window, which then says to download it.

**Download**, on a file, on what a task left or on a program the server
keeps, saves it in your Downloads folder (your home folder when the system
names none), with its progress and a way to cancel. A file that is already
there is never written over: the new one gets a number. The program
downloads it itself, with its own credential.

## Play on a gaming computer

In the Games section, **Open Moonlight** on the page of
[a game](play-games.md#play-a-game-on-whichever-computer-is-free), or choosing
an app of a [gaming computer](../adr/0050-playing-games.md), starts
[Moonlight](https://moonlight-stream.org) on this computer, streaming that
app. Install Moonlight first, and **pair this computer with the gaming
computer inside Moonlight**: paapeOS neither pairs nor streams, and
nothing in this window says whether you have paired.

The window reads the computer with the program's own credential and starts
Moonlight only when the server shows that it answers; while it is being
woken, the window waits. It runs `moonlight stream <address> <app>`, each
value as one argument and never through a shell, and refuses a value that
starts with `-`.

Moonlight is looked for, in this order:

| System | Where |
|---|---|
| Linux | `moonlight` on `PATH`, then the Flatpak `com.moonlight_stream.Moonlight` (yours, then the system's) |
| Windows | `Moonlight.exe` on `PATH`, then `Moonlight Game Streaming` under Program Files |
| macOS | `Moonlight` on `PATH`, then `Moonlight.app` in `/Applications`, then in `~/Applications` |

A copy kept anywhere else (a portable folder, an AppImage, a Snap) is not
found: put it on `PATH` under that name.

## Options

| Option | Environment | In the configuration file | What |
|---|---|---|---|
| `--url` | `PAAPEOS_URL` | `url` | the server's address |
| `--ca-cert` | `PAAPEOS_CA_CERT` | `ca_cert` | a certificate authority (PEM) to trust, such as the house's own ([trust the house](trust-the-house.md)) |
| `--config` | `PAAPEOS_CONFIG` | | another configuration file than the `paapeos` command's |
| `--fullscreen` | | | open in full screen |

The window's size and place are kept in `desktop.toml`, beside the
configuration file, and come back unless the screen they were on is gone.

## Use another server

**Use another server**, in the menu under the paapeOS mark and in Settings, About,
asks for its address. The credential of the present server stays in the
vault: type its address again to go back to it.

## Sign this device out

**Sign out of this device**, in the control centre and in Settings, About, asks once, revokes the
credential on the server, forgets it here and shows the first screen. If the
server cannot be told, the window says so: revoke the device under
**Devices** from another one.

The command line does the same:

```sh
paapeos-desktop sign-out
```

On Windows the
program has no console and prints nothing there; add `| Out-Host` in
PowerShell to read what it says. Revoking it
under **Devices** from another device works too: the window asks to be
approved again the next time it talks to the server.

## When it does not work

| The window says | Why, and what to do |
|---|---|
| This server does not serve the visual shell yet | Set `shell = true` in `[server]` and restart the server. |
| Is this your server? | Nobody this computer trusts signed the server's certificate. Compare the fingerprint shown with the one a signed-in device shows (Settings, Certificates) and say that it is the same: the program keeps the authority. `--ca-cert` gives it beforehand, and is remembered too. |
| The server is not answering (`D-NET-…`) | The address is wrong or the server is down. The window asks again by itself, after 5 seconds, 10, then every 30, and opens the shell when the server comes back. **Change the server** asks for the address again; **Details** says what the connection said. |
| paapeOS ended unexpectedly last time | The program crashed. The page shows a [report](read-reports.md#from-the-other-applications) you can send to your server or throw away. |
| Wrong name or password | Which of the two is not said. Forgot it? [Choose another one](sign-in-on-a-new-device.md#with-your-name-and-your-password). |
| Wrong name or password, and they are right | Your user has [two-step verification](sign-in-on-a-new-device.md#with-a-code-of-an-authenticator-app-too) and this program is older than 0.19.0: update it. |
| Too many attempts | The page says how long to wait before the next one. |
| This server now asks you to sign in | It let everybody in until now. Type your name and your password, or approve the code from a device where you are signed in. |
| The sign-in was denied, or the code expired | **Try again** asks for a new code. |
| Moonlight was not found on this computer | Install it, or put it on `PATH` ([where it is looked for](#play-on-a-gaming-computer)). |
| The computer is off | Wake it from the Games section, then **Try again**. |
| No vault (after approving) | Start your desktop's keyring (GNOME Keyring, KWallet), or approve the program each time it opens. |

What the shell keeps for a person (the theme and the arrangement of the
home screen) is kept under the program's own name, so the desktop starts
with the defaults even when your browser has your own arrangement: see the
consequences in [ADR 42](../adr/0042-desktop-client.md).

## Where it was tried

On 2026-12-22, and on a Mac with Apple silicon on 2026-12-23, on GitHub's
hosted runners, by the scripts of `.github/live/desktop`
([live tests](../../CONTRIBUTING.md#live-tests)):

| System | Started from | Webview | Vault |
|---|---|---|---|
| Windows Server 2025 | the Start menu's shortcut | WebView2 | Credential Manager |
| macOS 15.8, on Intel | `~/Applications/paapeOS.app` | WKWebView | Keychain |
| macOS 15.8, on Apple silicon | `~/Applications/paapeOS.app` | WKWebView | Keychain |

On each, `install` wrote the entry and the program started from it, showed
the code, and drew the shell once the code was approved through the
server's pages. Closed and started again, it opened the shell with no code,
and the server listed the same one device. A service picked in the shell's
search opened in a window of its own, with the service's name as its title
and its page loaded. `sign-out` revoked the device, and `uninstall` left
nothing of the entry. Each run keeps its pictures of the windows.

The screen was the hosted runner's, not a physical monitor. The program was
built unoptimised, the server was on the same machine over `http`, and its
address was already in the configuration file: typing it on the first run and
Windows 10 and 11 were not part of these runs.

On the Mac with Apple silicon, the program the 0.14.0 release published was
also downloaded, checked against the release's `SHA256SUMS`, unpacked and
asked for its `--version`. The walk above was with the program built there
from the source.

The same day, on the same kind of runner, the Windows installer was
installed, the program opened its window from the Start menu's shortcut, and
removing the package left nothing of it (`.github/live/desktop/msi.sh`). The
Linux program was started only as far as `--version`, on Debian 12 and 13,
Ubuntu 24.04 and Fedora 43 with the webview package named above, and so was
the macOS one for Intel.
SmartScreen's and Gatekeeper's warnings were not seen: a runner does not show
them.
