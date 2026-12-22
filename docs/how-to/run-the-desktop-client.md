# How to run paapeOS as a desktop application

`paapeos-desktop` opens the [visual shell](../explanation/visual-shell.md)
in a window of its own on Linux, Windows and macOS, with no tabs and no
address bar. It signs in by approval from a device where you are already
signed in, keeps its credential in the system's vault, and opens the
services your server lists in windows of their own. Why it is built this
way is in [ADR 42](../adr/0042-desktop-client.md).

You need a paapeOS server with the shell on:

```toml
[server]
shell = true
```

and, unless the server is in open mode, a device already signed in with a
browser to approve this one ([sign in on a new device](sign-in-on-a-new-device.md)).

## Build it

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
3. The window shows a code such as `BCDF-GHJK` and a QR code. On your
   phone, scan it, or open **Devices**, then **Approve a device**, and
   type the code. Approve it only if this window shows the same code, and
   give it a name you will recognise, such as `desktop`.
4. Within a few seconds the shell opens.

The program now acts as `<you>/desktop`, listed under **Devices** with the
others and in the audit log under that name. Its credential is kept in the
Secret Service on Linux (GNOME Keyring, KWallet and others), in the
Credential Manager on Windows, in the Keychain on macOS, never in a file;
the next time, the shell opens straight away.

A Linux desktop with no Secret Service running has no vault: the window
says so after you approve it, keeps the credential until it closes, and
asks again the next time.

## Services in their own windows

A link of the shell that opened in another tab in a browser (a service, a
web app) opens here in a window of paapeOS, titled with the service's name
and its logo, when its address is one your server lists, under
`/api/v1/services` or `/api/v1/apps`. Any other address opens in your
browser, and so does a link inside a service's window that leaves that
service. The service's own sign-in is its own: its window keeps its
cookies, and paapeOS's credential is never sent to it.

A service's window has no address bar. paapeOS itself never asks for a
password or a token in a window, only for an approval on another device:
a window that asks for one is the service's own, or is imitating it.

## Options

| Option | Environment | In the configuration file | What |
|---|---|---|---|
| `--url` | `PAAPEOS_URL` | `url` | the server's address |
| `--ca-cert` | `PAAPEOS_CA_CERT` | `ca_cert` | a certificate authority (PEM) to trust, such as the house's own ([trust the house](trust-the-house.md)) |
| `--config` | `PAAPEOS_CONFIG` | | another configuration file than the `paapeos` command's |
| `--fullscreen` | | | open in full screen |

The window's size and place are kept in `desktop.toml`, beside the
configuration file, and come back unless the screen they were on is gone.

## Sign this device out

Sign-out is available through the command line.

```sh
paapeos-desktop sign-out
```

revokes the credential on the server and forgets it here. Revoking it
under **Devices** from another device works too: the window asks to be
approved again the next time it talks to the server.

## When it does not work

| The window says | Why, and what to do |
|---|---|
| This server does not serve the visual shell yet | Set `shell = true` in `[server]` and restart the server. |
| The server at … did not answer | The address is wrong, the server is down, or its certificate is not trusted: pass `--ca-cert` with the authority that signed it. **Change the server** asks for the address again. |
| The sign-in was denied, or the code expired | **Try again** asks for a new code. |
| No vault (after approving) | Start your desktop's keyring (GNOME Keyring, KWallet), or approve the program each time it opens. |

What the shell keeps for a person (the theme and the arrangement of the
home screen) is kept under the program's own name, so the desktop starts
with the defaults even when your browser has your own arrangement: see the
consequences in [ADR 42](../adr/0042-desktop-client.md).

## Where it was tried

On 2026-12-22, on GitHub's hosted runners, by the scripts of
`.github/live/desktop` ([live tests](../../CONTRIBUTING.md#live-tests)):

| System | Started from | Webview | Vault |
|---|---|---|---|
| Windows Server 2025 | the Start menu's shortcut | WebView2 | Credential Manager |
| macOS 15.8, on Intel | `~/Applications/paapeOS.app` | WKWebView | Keychain |

On each, `install` wrote the entry and the program started from it, showed
the code, and drew the shell once the code was approved through the
server's pages. Closed and started again, it opened the shell with no code,
and the server listed the same one device. A service picked in the shell's
search opened in a window of its own, with the service's name as its title
and its page loaded. `sign-out` revoked the device, and `uninstall` left
nothing of the entry. Each run keeps its pictures of the windows.

The screen was the hosted runner's, not a physical monitor. The program was
built unoptimised, the server was on the same machine over `http`, and its
address was already in the configuration file: typing it on the first run,
Windows 10 and 11 and a Mac with Apple silicon were not part of these runs.
